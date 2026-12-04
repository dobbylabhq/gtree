// 终端连接:终端时间线协议 WS /api/tl/<tab>(docs/mobile.md 第八节;电脑那头见 gtree-remote/src/timeline.rs)。
//
// 电脑 → 这里:init(实时区整屏 + 目录 + 最后那块没满的行)、live(跟随时的变化,合批限频)、more(不跟随时「多了几行」)、
//             blocks / range(要来的历史)、title、exit。原样(改名 tl-*)转给终端页面,页面自己管历史区。
// 页面 → 这里:tl-follow(停没停在底部)转给电脑;tl-need(看得见的历史没拿到)先查缓存,没有才问电脑。
// 块按指纹缓存:内存里一份,Storage 里存最近用过的一批(网页版的 localStorage 只有约 5MB,按总字数封顶),换会话 / 重连都能命中。
// 缓存是明文的终端内容:键里带「哪台电脑」(连接码单向算出的标记),电脑上移除这台手机 / 换连接码 / 拒绝时清掉那台电脑的。
// 输入按帧合并:一帧最多发一条。
import { signal, Storage } from "nsh";
import { t } from "../i18n";
import type { TerminalConn } from "../ui/terminal/Terminal";
import { backoff } from "./client";
import type { ChanSocket, E2EChannel } from "./e2e";

export type TermState = "connecting" | "online" | "reconnecting" | "exited";

type Line = [string, ...number[]];
type TlMsg = { t: string; [k: string]: unknown };

const BLOCK = 256;

// ───────── 块缓存(按指纹,内容永不变) ─────────

const IDX_KEY = "gtree.tl.idx";
const PERSIST_MAX_CHARS = 2_000_000;
const MEM_MAX = 600;

class BlockCache {
  private mem = new Map<string, Line[]>();
  /** 存进 Storage 的:fp → 字数,最近用过的在后 */
  private idx = new Map<string, number>();
  private loaded: Promise<void>;
  private saveTimer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    this.loaded = (async () => {
      try {
        const raw = await Storage.getItem(IDX_KEY);
        if (raw) for (const [fp, n] of JSON.parse(raw) as [string, number][]) this.idx.set(fp, n);
      } catch {
        /* 读不到就当空的 */
      }
    })();
  }

  /** 清掉一台电脑的全部缓存(`scope` 见 E2EChannel.cacheScope)。 */
  async clearScope(scope: string) {
    const pre = `${scope}.`;
    for (const k of [...this.mem.keys()]) if (k.startsWith(pre)) this.mem.delete(k);
    await this.loaded;
    for (const k of [...this.idx.keys()]) {
      if (!k.startsWith(pre)) continue;
      this.idx.delete(k);
      Storage.removeItem(`gtree.tl.${k}`).catch(() => {});
    }
    this.saveIdx();
  }

  /** `fp` 是「电脑标记.指纹」。 */
  async get(fp: string): Promise<Line[] | undefined> {
    const m = this.mem.get(fp);
    if (m) {
      this.mem.delete(fp);
      this.mem.set(fp, m);
      return m;
    }
    await this.loaded;
    if (!this.idx.has(fp)) return undefined;
    try {
      const raw = await Storage.getItem(`gtree.tl.${fp}`);
      if (!raw) {
        this.idx.delete(fp);
        return undefined;
      }
      const lines = JSON.parse(raw) as Line[];
      this.remember(fp, lines);
      const n = this.idx.get(fp)!;
      this.idx.delete(fp);
      this.idx.set(fp, n);
      this.saveIdx();
      return lines;
    } catch {
      return undefined;
    }
  }

  put(fp: string, lines: Line[]) {
    this.remember(fp, lines);
    void (async () => {
      await this.loaded;
      if (this.idx.has(fp)) return;
      const raw = JSON.stringify(lines);
      try {
        await Storage.setItem(`gtree.tl.${fp}`, raw);
      } catch {
        return;
      }
      this.idx.set(fp, raw.length);
      // 超了就从最久没用的丢起
      let total = 0;
      for (const n of this.idx.values()) total += n;
      for (const [old, n] of this.idx) {
        if (total <= PERSIST_MAX_CHARS) break;
        this.idx.delete(old);
        total -= n;
        Storage.removeItem(`gtree.tl.${old}`).catch(() => {});
      }
      this.saveIdx();
    })();
  }

  private remember(fp: string, lines: Line[]) {
    this.mem.set(fp, lines);
    if (this.mem.size > MEM_MAX) this.mem.delete(this.mem.keys().next().value!);
  }

  private saveIdx() {
    if (this.saveTimer) return;
    this.saveTimer = setTimeout(() => {
      this.saveTimer = undefined;
      Storage.setItem(IDX_KEY, JSON.stringify([...this.idx])).catch(() => {});
    }, 500);
  }
}

const cache = new BlockCache();

/** 电脑不再允许这台手机(移除 / 换连接码 / 拒绝):把那台电脑的终端缓存清掉。 */
export function clearTermCache(scope: string) {
  void cache.clearScope(scope);
}

// ───────── 连接 ─────────

export class RemoteTerm implements TerminalConn {
  readonly state = signal<TermState>("connecting");
  readonly title = signal("");
  private ws: ChanSocket | undefined;
  private out: ((d: string) => void) | undefined;
  private tlOut: ((m: TlMsg) => void) | undefined;
  /** 页面还没订阅时先攒着(init 一定要送到) */
  private backlog: TlMsg[] = [];
  private size: { cols: number; rows: number } | undefined;
  private disposed = false;
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** 块号 → 指纹(已满的块) */
  private fps = new Map<number, string>();
  private following = true;
  private inbuf = "";
  private inQueued = false;
  /** 收到过 init 了:之后的 init(断线重连 / 换路)让页面保留历史区和滚动位置 */
  private inited = false;
  private offUp: (() => void) | undefined;

  constructor(
    private chan: E2EChannel,
    private tab: string,
  ) {
    // 通道通了 / 换了路:在当前通道上重新订阅(换路时新的开好了才关旧的,界面不闪);重连不自己另起一套(client.ts)
    this.offUp = chan.onUp((_route, switched) => {
      if (this.disposed || this.state() === "exited") return;
      if (switched) this.open(true);
      else if (!this.ws) {
        if (this.timer) clearTimeout(this.timer);
        this.timer = undefined;
        this.open();
      }
    });
    this.open();
  }

  subscribe(onOutput: (data: string) => void) {
    this.out = onOutput;
    return () => {
      if (this.out === onOutput) this.out = undefined;
    };
  }

  readonly timeline = {
    listen: (cb: (m: TlMsg) => void) => {
      this.tlOut = cb;
      for (const m of this.backlog.splice(0)) cb(m);
      return () => {
        if (this.tlOut === cb) this.tlOut = undefined;
      };
    },
    request: (m: object) => this.fromPage(m as TlMsg),
  };

  private toPage(m: TlMsg) {
    if (this.tlOut) this.tlOut(m);
    else this.backlog.push(m);
  }

  send(data: string) {
    // 按帧合并:同一帧里的按键 / 粘贴拼成一条
    this.inbuf += data;
    if (this.inQueued) return;
    this.inQueued = true;
    requestAnimationFrame(() => {
      this.inQueued = false;
      const d = this.inbuf;
      this.inbuf = "";
      if (d) this.post({ t: "in", d });
    });
  }

  /** 打开了「用手机尺寸」(或开着时量出新尺寸):电脑按手机的行列改。 */
  resize(cols: number, rows: number) {
    this.size = { cols, rows };
    this.post({ t: "resize", cols, rows });
  }

  /** 关掉了「用手机尺寸」:尺寸还给电脑。 */
  release() {
    if (!this.size) return;
    this.size = undefined;
    this.post({ t: "release" });
    // 页面上的开关跟着关(锁屏 / 切后台时是这里放的手,页面不知道;不关的话页面一重排又把尺寸要回去)
    this.toPage({ t: "tl-own-off" });
  }

  /** 手机锁屏 / 切到后台:用着手机尺寸的话还给电脑(连接留着;回来时不自动要回,页面上的开关会跟着关掉)。 */
  pause() {
    if (this.disposed) return;
    this.release();
  }

  /** 重连立刻试(切回前台)。 */
  reconnectNow() {
    if (this.disposed || this.state() === "exited" || this.state() === "online") return;
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    this.attempt = 0;
    this.open();
  }

  /** 离开终端页:先告诉电脑「手机放手了」(电脑恢复自己的尺寸),再关。 */
  dispose() {
    if (this.disposed) return;
    this.release();
    this.disposed = true;
    this.offUp?.();
    if (this.timer) clearTimeout(this.timer);
    const ws = this.ws;
    this.ws = undefined;
    if (ws) {
      ws.onclose = ws.onmessage = ws.onopen = null;
      setTimeout(() => {
        try {
          ws.close();
        } catch {
          /* 已关 */
        }
      }, 200);
    }
  }

  private post(m: object) {
    const ws = this.ws;
    if (ws && ws.readyState === 1) ws.send(JSON.stringify(m));
  }

  /** 页面要的:跟随状态转给电脑;历史先查缓存。 */
  private async fromPage(m: TlMsg) {
    if (m.t === "tl-follow") {
      this.following = !!m.on;
      this.post({ t: "follow", on: !!m.on, have: m.have });
      return;
    }
    if (m.t !== "tl-need") return;
    const ask: number[] = [];
    for (const i of (m.blocks as number[]) ?? []) {
      const fp = this.fps.get(i);
      const hit = fp ? await cache.get(`${this.chan.cacheScope}.${fp}`) : undefined;
      if (hit) this.toPage({ t: "tl-lines", from: i * BLOCK, lines: hit });
      else ask.push(i);
    }
    for (let k = 0; k < ask.length; k += 16) this.post({ t: "blocks", ids: ask.slice(k, k + 16) });
    for (const [from, to] of (m.ranges as [number, number][]) ?? []) this.post({ t: "range", from, to });
  }

  private noteFps(from: unknown, list: unknown) {
    if (typeof from !== "number" || !Array.isArray(list)) return;
    list.forEach((fp, k) => typeof fp === "string" && this.fps.set(from + k, fp));
  }

  /** 这个终端在电脑上已经没了:停止重连,终端里留一句话。 */
  private ended(ws: ChanSocket) {
    this.state.set("exited");
    this.out?.(`\r\n\x1b[2m${t().term.closedOnComputer}\x1b[0m\r\n`);
    this.disposed = true;
    this.offUp?.();
    this.ws = undefined;
    ws.onclose = null;
    try {
      ws.close();
    } catch {
      /* 已关 */
    }
  }

  /** `swap`:换路时在新通道上开,开好了再关旧的(旧的这期间照常收);否则直接换。 */
  private open(swap = false) {
    if (this.disposed) return;
    const old = this.ws;
    const ws = this.chan.openSocket(`/api/tl/${encodeURIComponent(this.tab)}`);
    if (!swap) this.ws = ws;
    ws.onopen = () => {
      if (swap) {
        if (old && old !== this.ws) return ws.close(); // 期间又换过一次
        this.ws = ws;
        if (old) {
          old.onopen = old.onmessage = old.onclose = null;
          old.close();
        }
      }
      this.attempt = 0;
      this.state.set("online");
      // 断开时电脑已经把尺寸要回去了:重连后不自动再要,页面上的开关跟着关掉
      if (this.size) {
        this.size = undefined;
        this.toPage({ t: "tl-own-off" });
      }
    };
    ws.onmessage = (e) => {
      let m: TlMsg;
      try {
        m = JSON.parse(String(e.data));
      } catch {
        return;
      }
      // 换路时新连接开好之前,旧的那条还在收:只认现在这条
      if (swap && this.ws !== ws) return;
      switch (m.t) {
        case "init":
          this.fps.clear();
          this.noteFps(m.first, m.fps);
          // 重连 / 换路后的 init:页面保留已有的历史和滚动位置(只换掉变了的块),不跳回底部
          this.toPage({ ...m, t: "tl-init", resume: this.inited });
          this.inited = true;
          break;
        case "live":
          this.noteFps(m.fps_from, m.fps);
          this.toPage({ ...m, t: "tl-live" });
          break;
        case "more":
          this.toPage({ t: "tl-more", total: m.total });
          break;
        case "blocks":
          for (const b of (m.list as { i: number; fp: string; lines: Line[] }[]) ?? []) {
            this.fps.set(b.i, b.fp);
            cache.put(`${this.chan.cacheScope}.${b.fp}`, b.lines);
            this.toPage({ t: "tl-lines", from: b.i * BLOCK, lines: b.lines });
          }
          break;
        case "range":
          this.toPage({ t: "tl-lines", from: m.from, lines: m.lines });
          break;
        case "title":
          this.title.set(String(m.s ?? ""));
          break;
        case "exit":
          this.ended(ws);
          break;
      }
    };
    ws.onclose = () => {
      if (this.ws !== ws || this.disposed) return;
      // 电脑上没有这个终端了(标签关了,或断线期间 gtree 重启过):再连也是 404,别一直显示「正在重新连接电脑」
      if (ws.rejected === 404) return this.ended(ws);
      this.ws = undefined;
      // 整条通道断了:等通道重新通了(onUp)再订阅,不自己另起重连
      if (ws.channelDown) return void this.state.set("reconnecting");
      this.state.set(this.attempt === 0 && this.state() === "connecting" ? "connecting" : "reconnecting");
      this.timer = setTimeout(() => this.open(), backoff(this.attempt++));
    };
  }
}
