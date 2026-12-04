// 对话视图连接:WS /api/convo/<tab>(todo B15;电脑那头见 gtree-remote/src/convo.rs、gtree-ui/src/remote/convo.rs)。
//
// 电脑 → 这里:init(最近几轮)/ ev(新增)/ page(往上翻)/ reset / status / said / img_ok / img_err / none / exit。
// 这里 → 电脑:before / say / key / img(图片分块)。
// 断线重连带着游标(会话 id、重写次数、读到哪),电脑只补缺的;事件按 id 去重。
import { signal } from "nsh";
import { t } from "../i18n";
import { backoff } from "./client";
import type { ChanSocket, E2EChannel } from "./e2e";

/** starting:刚新开的会话,电脑那边 Claude Code 还在启动、会话记录还没出来(出来了自动接上)。 */
export type ConvoState = "connecting" | "online" | "reconnecting" | "starting" | "none" | "exited";

/** 电脑发来的一件事(字段见 gtree-ui/src/remote/convo.rs 的 event_json)。 */
export type Ev =
  | { k: "user"; id: string; off: number; ts: string; text: string; images: number; queued: boolean }
  | { k: "text"; id: string; off: number; ts: string; md: string }
  | { k: "think"; id: string; off: number; ts: string; ms: number }
  | { k: "tool"; id: string; off: number; ts: string; call: string; tool: string; title: string; detail: string; q?: { q: string; h: string; o: [string, string][] }[] }
  | { k: "end"; id: string; off: number; ts: string; call: string; ok: boolean; preview: string; lines: number; ans?: [string, string][] }
  | { k: "turn"; id: string; off: number; ts: string; ms: number }
  | { k: "notice"; id: string; off: number; ts: string; what: "interrupted" | "task" | "recap"; text?: string };

export type Status = { phase: "idle" | "working" | "tool" | "waiting" | "error" | "exited"; mode: string | null; since: number; detail: string };

/** 还没确认送到的一句话(先显示出来,电脑回 said 后去掉或标失败)。 */
export type Pending = { cid: string; text: string; images: number; state: "sending" | "failed"; err?: string };

type Msg = { t: string; [k: string]: unknown };

/** 图片每块多大(解码后;电脑那头上限 128KB)。 */
const CHUNK = 96 * 1024;

export const sayError = (code?: string) => (code && t().chat.sayErr[code]) || t().chat.sayErrDefault;

let seq = 0;
const newId = (p: string) => `${p}${Date.now().toString(36)}${(seq++).toString(36)}`;

function toB64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

export class RemoteConvo {
  readonly state = signal<ConvoState>("connecting");
  /** 按时间顺序的事件(已去重) */
  readonly events = signal<Ev[]>([]);
  readonly status = signal<Status | null>(null);
  readonly pending = signal<Pending[]>([]);
  /** 还有更早的可以往上翻 */
  readonly moreBefore = signal(false);
  readonly loadingBefore = signal(false);
  /** 会话里能用的技能:[名字, 说明] */
  readonly skills = signal<[string, string][]>([]);
  private ws: ChanSocket | undefined;
  private disposed = false;
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private cursor: { sid: string; epoch: number; off: number } | undefined;
  /** 最早一件事的偏移(往上翻从这里往前要) */
  private from = 0;
  private ids = new Set<string>();
  private imgWait = new Map<string, (ok: boolean, err?: string) => void>();
  private offUp: (() => void) | undefined;

  constructor(
    private chan: E2EChannel,
    private tab: string,
  ) {
    // 通道通了 / 换了路:带着游标重新订阅(只补缺的,已有的对话和滚动位置不动);换路时新的开好了才关旧的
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

  /** 发一句话(可带已经选好的图片)。图片先一张张传上去,都好了再发。 */
  async say(text: string, files: File[] = []) {
    const cid = newId("c");
    this.pending.set([...this.pending(), { cid, text, images: files.length, state: "sending" }]);
    const ids: string[] = [];
    for (const f of files) {
      const id = newId("i");
      const ok = await this.upload(id, new Uint8Array(await f.arrayBuffer()));
      if (!ok) return this.fail(cid, "missing_image");
      ids.push(id);
    }
    if (!this.post({ t: "say", text, cid, images: ids })) this.fail(cid, "offline");
  }

  /** 停下(Esc)/ 切模式(⇧Tab)。 */
  key(k: "esc" | "shift-tab") {
    this.post({ t: "key", k });
  }

  /** 往上翻:要最早那件事之前的几轮。 */
  loadBefore() {
    if (!this.moreBefore() || this.loadingBefore()) return;
    if (this.post({ t: "before", off: this.from, turns: 3 })) this.loadingBefore.set(true);
  }

  retryPending(cid: string) {
    const p = this.pending().find((x) => x.cid === cid);
    if (!p) return;
    this.pending.set(this.pending().filter((x) => x.cid !== cid));
    void this.say(p.text);
  }

  dismissPending(cid: string) {
    this.pending.set(this.pending().filter((x) => x.cid !== cid));
  }

  reconnectNow() {
    if (this.disposed || this.state() === "online" || this.state() === "exited") return;
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    this.attempt = 0;
    this.open();
  }

  dispose() {
    this.disposed = true;
    this.offUp?.();
    if (this.timer) clearTimeout(this.timer);
    const ws = this.ws;
    this.ws = undefined;
    if (ws) {
      ws.onclose = ws.onmessage = ws.onopen = null;
      try {
        ws.close();
      } catch {
        /* 已关 */
      }
    }
  }

  private fail(cid: string, err: string) {
    this.pending.set(this.pending().map((p) => (p.cid === cid ? { ...p, state: "failed", err } : p)));
  }

  private upload(id: string, bytes: Uint8Array): Promise<boolean> {
    return new Promise((resolve) => {
      this.imgWait.set(id, (ok) => resolve(ok));
      const n = Math.max(1, Math.ceil(bytes.length / CHUNK));
      for (let i = 0; i < n; i++) {
        const d = toB64(bytes.subarray(i * CHUNK, (i + 1) * CHUNK));
        if (!this.post({ t: "img", id, seq: i, last: i === n - 1, d })) {
          this.imgWait.delete(id);
          return resolve(false);
        }
      }
      setTimeout(() => {
        if (this.imgWait.delete(id)) resolve(false);
      }, 60_000);
    });
  }

  private post(m: object): boolean {
    const ws = this.ws;
    if (!ws || ws.readyState !== 1) return false;
    ws.send(JSON.stringify(m));
    return true;
  }

  /** 新事件并进来:按 id 去重,按偏移排(往上翻来的插在前面)。 */
  private merge(list: Ev[], front: boolean) {
    const fresh = list.filter((e) => !this.ids.has(e.id));
    if (!fresh.length) return;
    for (const e of fresh) this.ids.add(e.id);
    this.events.set(front ? [...fresh, ...this.events()] : [...this.events(), ...fresh]);
    // 自己发的话出现在记录里了:把对应的「发送中」去掉(按文字认;同样的话发两次时先到先认)
    const typed = fresh.filter((e): e is Extract<Ev, { k: "user" }> => e.k === "user");
    if (typed.length) {
      let pend = this.pending();
      for (const u of typed) {
        const i = pend.findIndex((p) => p.text.trim() === u.text.trim());
        if (i >= 0) pend = pend.filter((_, j) => j !== i);
      }
      this.pending.set(pend);
    }
  }

  /** `swap`:换路时在新通道上开,开好了再关旧的;否则直接换。 */
  private open(swap = false) {
    if (this.disposed) return;
    const c = this.cursor;
    const q = c ? `?sid=${encodeURIComponent(c.sid)}&epoch=${c.epoch}&off=${c.off}` : "";
    const old = this.ws;
    const ws = this.chan.openSocket(`/api/convo/${encodeURIComponent(this.tab)}${q}`);
    if (!swap) this.ws = ws;
    ws.onopen = () => {
      if (swap) {
        if (old && old !== this.ws) return ws.close();
        this.ws = ws;
        if (old) {
          old.onopen = old.onmessage = old.onclose = null;
          old.close();
        }
      }
      this.attempt = 0;
      this.state.set("online");
    };
    ws.onmessage = (e) => {
      let m: Msg;
      try {
        m = JSON.parse(String(e.data));
      } catch {
        return;
      }
      // 换路时新连接开好之前,旧的那条还在收:只认现在这条(新的从游标处补,按 id 去重)
      if (swap && this.ws !== ws) return;
      switch (m.t) {
        case "init":
          this.ids.clear();
          this.events.set([]);
          this.from = Number(m.from) || 0;
          this.moreBefore.set(!!m.more_before);
          this.cursor = { sid: String(m.sid), epoch: Number(m.epoch) || 0, off: Number(m.off) || 0 };
          this.merge((m.events as Ev[]) ?? [], false);
          break;
        case "ev":
          if (this.cursor && m.sid === this.cursor.sid) this.cursor.off = Number(m.off) || this.cursor.off;
          this.merge((m.events as Ev[]) ?? [], false);
          break;
        case "page":
          this.loadingBefore.set(false);
          this.from = Number(m.from) || 0;
          this.moreBefore.set(!!m.more_before);
          this.merge((m.events as Ev[]) ?? [], true);
          break;
        case "reset":
          this.cursor = undefined;
          break;
        case "status":
          this.status.set({ phase: m.phase as Status["phase"], mode: (m.mode as string) ?? null, since: Number(m.since) || 0, detail: String(m.detail ?? "") });
          break;
        case "said":
          if (m.ok) {
            // 送进去了;等记录里出现这句再去掉(merge 里),太久没出现也去掉
            const cid = String(m.cid);
            setTimeout(() => this.dismissPending(cid), 120_000);
          } else this.fail(String(m.cid), String(m.err ?? ""));
          break;
        case "img_ok":
        case "img_err": {
          const id = String(m.id);
          const cb = this.imgWait.get(id);
          this.imgWait.delete(id);
          cb?.(m.t === "img_ok", m.err as string | undefined);
          break;
        }
        case "cmds":
          this.skills.set(((m.skills as [string, string][]) ?? []).filter((x) => Array.isArray(x) && typeof x[0] === "string"));
          break;
        case "starting":
          this.state.set("starting");
          break;
        case "none":
          this.state.set("none");
          break;
        case "exit":
          this.state.set("exited");
          this.dispose();
          break;
      }
    };
    ws.onclose = () => {
      if (this.ws !== ws || this.disposed) return;
      if (ws.rejected === 404) {
        this.state.set("exited");
        return this.dispose();
      }
      this.ws = undefined;
      this.state.set("reconnecting");
      // 整条通道断了:等通道重新通了(onUp)再订阅,不自己另起重连
      if (ws.channelDown) return;
      this.timer = setTimeout(() => this.open(), backoff(this.attempt++));
    };
  }
}
