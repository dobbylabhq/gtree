// Remote:连桌面 gtree 的客户端(接口约定见 docs/mobile.md 第六节)。
// 所有请求和 WS 都走 e2e.ts 里的一条端到端加密通道(连接码只参与握手、不上网;设备 id / 名字在通道的第一帧里)。
//   连上:几条路一起试(e2e.ts),第一帧 state 里就有电脑名 / 版本 / 语言和 agent 快照(PROTO 4,合并握手);
//         老电脑没有就照旧 GET /api/hello、/api/agents
//   events:WS /api/events(带 `?have=<快照指纹>`,同一份不再推),推 {t:"agents",...}
//   answer:POST /api/answer { tab, key };delegate:POST /api/delegate { id, approve }(委派卡片);task:POST /api/task(新开任务)
//   term:WS /api/tl/<tab>(见 term.ts);convo:WS /api/convo/<tab>(见 convo.ts)
//
// **连接状态只有一套**(2026-12):断线重连、回到前台、走中继时后台探直连,全在这里 + E2EChannel 里决定,
// 终端 / 对话页不自己重连,只在通道的 onUp 里重新订阅(换路时界面不闪、不回到「正在接上电脑…」)。
import { Buffer } from "buffer";
import { signal } from "nsh";
import type { ConnState } from "../source";
import { type ChanSocket, E2EChannel, type E2EResponse, type StateMsg } from "./e2e";
import { RemoteError } from "./errors";
import { diagnose, type Reason } from "./diagnose";
import { isRelayBase, mergeRoutes, PROBE_EVERY_MS, QUICK_PROBE_MS, resumeAction, shouldProbe, usable, type Route, type RouteKind } from "./route";
import { type BrowseReason, shouldBrowse } from "./mdns";
import type { ApiAgents } from "./map";

export interface RemoteConfig {
  /** 电脑上 gtree 的主地址,如 http://192.168.1.5:7788,或经中继 https://relay.example.com/c/<路由令牌>(不带末尾斜杠)。 */
  base: string;
  /** 所有路线(2026-12 起;老配置没有,只有 base)。 */
  routes?: Route[];
  /** 钉住的电脑指纹(链接 v2 带的 h=,或第一次连上时记下的)。 */
  hostFp?: string;
  /** 页面是 https 的网页:浏览器不许连 http 地址,http 的路不试。
   *  (老版本存下的配置里可能还有 `alts`:B13 第 10 步的「其他地址」,已不再用,读到也不理。) */
  secureOnly?: boolean;
  key: string;
  /** 设备配对:这台手机的 id 和名字(放在加密通道握手后的第一帧里)。 */
  device?: string;
  deviceName?: string;
}

export interface Hello {
  name?: string;
  version?: string;
  lang?: string;
}

export { RemoteError, wsBase } from "./errors";

/** `localCheck`:手机自己由这次握手算的配对校验码(电脑够新时才有),有就用它、不信电脑给的 —— 中间人能改电脑那份。 */
async function failure(res: E2EResponse, localCheck?: string): Promise<RemoteError> {
  let code: string | undefined;
  let computer: string | undefined;
  let check: string | undefined;
  try {
    const j = JSON.parse(new TextDecoder().decode(res.body));
    code = typeof j.error === "string" ? j.error : undefined;
    computer = typeof j.name === "string" ? j.name : typeof j.computer === "string" ? j.computer : undefined;
    check = localCheck ?? (typeof j.check === "string" && /^[0-9]{4}$/.test(j.check) ? j.check : undefined);
  } catch {
    /* 不是 JSON */
  }
  return new RemoteError(res.status, undefined, code, computer, check);
}

/** 重连间隔:刚断的第一次立刻,之后 1、2、4、8、15 秒封顶。 */
export const backoff = (n: number) => (n <= 0 ? 0 : Math.min(15000, 1000 * 2 ** Math.min(n - 1, 4)));

/** 一条路为什么不通(诊断给界面的)。 */
export interface RouteReason {
  kind: RouteKind;
  reason: Reason;
}

export interface RemoteHandlers {
  onAgents: (data: ApiAgents) => void;
  onState: (s: ConnState) => void;
  onHello: (h: Hello) => void;
  /** 连接码被拒(401):不再重连。 */
  onBadKey: () => void;
  /** 连接码对、但这台手机还没被电脑允许:每 2 秒重试,允许后 onAllowed。
   *  `check` = 配对校验码(和电脑上的提示对得上才该点允许);`limited` = 电脑最近收到的新请求太多,这次没弹提示(15 秒后再试)。 */
  onPending: (computer?: string, check?: string, limited?: boolean) => void;
  /** 电脑拒绝了这台手机:不再重连(用户点「重新请求」才再来)。 */
  onDenied: (computer?: string) => void;
  /** 连上了(含被允许后第一次连上)。 */
  onAllowed: () => void;
  /** 两边协议版本不兼容(426):`desktop` = 电脑上的 gtree 太旧,`phone` = 手机网页 / App 太旧。不再重连。 */
  onIncompatible?: (which: "desktop" | "phone") => void;
  /** 连续连不上时探出来的原因,每条路一条(连上后回空)。 */
  onReason?: (r: RouteReason[]) => void;
  /** 现在走的路(连上 / 换路时);`switched` = 后台换路(界面只提示一下,别的不动)。 */
  onRoute?: (kind: RouteKind, switched: boolean) => void;
  /** 能不能放心点按钮:回到前台还没确认通着时是 false(回答按钮置灰)。 */
  onLink?: (ok: boolean) => void;
  /** 电脑给了新的路线 / 第一次记下电脑指纹:存进配置。 */
  onRoutes?: (routes: Route[]) => void;
  onPinned?: (fp: string) => void;
  /** 在局域网里找这台电脑(App 里的 Bonjour,见 discover.ts;网页版没有):返回找到的局域网路线(只是线索)。 */
  discover?: () => Promise<Route[]>;
}

export { isRelayBase } from "./route";

export class Remote {
  readonly cfg: RemoteConfig;
  private h: RemoteHandlers;
  private stopped = false;
  private ws: ChanSocket | undefined;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private pingTimer: ReturnType<typeof setInterval> | undefined;
  private probeTimer: ReturnType<typeof setInterval> | undefined;
  private attempt = 0;
  private busy = false;
  private everOnline = false;
  /** 电脑在通道里推来的最新一帧 state(等确认 → 允许时带着快照) */
  private fresh: StateMsg | undefined;
  private offs: (() => void)[] = [];
  readonly online = signal(false);

  constructor(cfg: RemoteConfig, h: RemoteHandlers) {
    this.cfg = cfg;
    this.h = h;
    this.chan = new E2EChannel(cfg.routes?.length ? cfg.routes : cfg.base, cfg.key, cfg.device, cfg.deviceName, cfg.secureOnly, cfg.hostFp);
    this.chan.onPinned = (fp) => h.onPinned?.(fp);
    this.chan.onState = (m) => {
      this.fresh = m;
      // 等确认时电脑上点了允许:马上接着连,不等 2 秒一轮
      if (this.pending && m.state === "allowed") this.reconnectNow();
    };
    this.offs.push(
      this.chan.onUp((route, switched) => {
        if (!switched) return; // 第一次 / 断了重连:connect() 自己接着做
        // 后台换路(中继 → 直连):在新通道上重新订阅事件,界面上什么都不动,只提示一下走哪条路
        this.openEvents(undefined, true);
        this.h.onRoute?.(route.kind, true);
      }),
      this.chan.onDown(() => {
        // 当前通道断了:立刻全部再试一轮(第一次不等),之后退避
        if (this.stopped) return;
        this.lost();
      }),
    );
  }

  /** 加密通道:所有请求和 WS 都复用它。 */
  readonly chan: E2EChannel;

  private async req<T>(path: string, init: { method?: string; body?: unknown } = {}, timeoutMs = 8000): Promise<T> {
    const res = await this.chan.request(
      init.method ?? "GET",
      path,
      {
        body: init.body !== undefined ? JSON.stringify(init.body) : undefined,
        headers: init.body !== undefined ? { "content-type": "application/json" } : {},
      },
      timeoutMs,
    );
    if (res.status >= 400) throw await failure(res, this.chan.pairCheck);
    const text = new TextDecoder().decode(res.body);
    return (text ? JSON.parse(text) : {}) as T;
  }

  hello() {
    return this.req<Hello>("/api/hello");
  }
  agents() {
    return this.req<ApiAgents>("/api/agents");
  }
  /** 取终端里点到的一张图,经通道取回、转成 data: 地址(看图器直接用)。不给 w 就是原图。
   *  失败抛 RemoteError:403 没权限、404 找不到、415 不是图片。 */
  async file(tab: string, path: string, w?: number): Promise<{ url: string; type: string }> {
    const res = await this.chan.request("GET", `/api/file?tab=${encodeURIComponent(tab)}&path=${encodeURIComponent(path)}${w ? `&w=${w}` : ""}`, {}, 30000);
    if (res.status >= 400) throw await failure(res);
    const type = res.headers["content-type"] ?? "";
    return { url: `data:${type || "application/octet-stream"};base64,${Buffer.from(res.body).toString("base64")}`, type };
  }
  /** 推送(B13 第 8 步):电脑的 VAPID 公钥、这台手机在电脑上开没开推送。501 = 电脑不提供推送。 */
  pushInfo() {
    return this.req<{ key: string; on: boolean }>("/api/push");
  }
  /** 把订阅交给电脑(按设备存);null = 关掉。 */
  setPush(sub: unknown | null) {
    return this.req<{ ok: boolean; on: boolean }>("/api/push", { method: "POST", body: { sub } });
  }

  /** 手机看不看得见(切到后台 / 回到前台):电脑据此决定「等你」要不要推送 —— 正开着看的不推。 */
  private visible = true;
  setVisible(v: boolean) {
    this.visible = v;
    this.ws?.send(JSON.stringify({ t: "vis", v }));
  }

  /** 往那个终端里按选项对应的键,带上看到的那块提示的指纹(电脑当场再认一遍画面,对得上才按)。
   *  409 `not_embedded` = 不是 gtree 内嵌终端;409 `prompt_changed` = 电脑上的画面已经变了,没按。 */
  answer(tab: string, key: string, fp?: { question: string; detail: string; options: string }) {
    return this.req<unknown>("/api/answer", { method: "POST", body: { tab, key, fp: fp ?? null } });
  }

  /** 批准 / 拒绝一张委派卡片(`id` 是电脑上的卡片 id,不带 `d:`)。409 `gone` = 电脑上已经处理过 / 发起方不等了,什么都没做。 */
  decideDelegate(id: string, approve: boolean) {
    return this.req<unknown>("/api/delegate", { method: "POST", body: { id, approve } });
  }

  /** 在电脑上那条线新开一个 agent 标签(mobile.md 1b),返回标签。`rid` 同一次点击的重发电脑只开一个。
   *  失败抛 RemoteError:403 `task_disabled` / 404 `no_worktree` / 422 `no_agent`、`bad_prompt` / 501 电脑太旧 / 503 `failed`。 */
  async startTask(path: string, agent: string, prompt: string, rid: string): Promise<string> {
    const r = await this.req<{ tab?: string }>("/api/task", { method: "POST", body: { path, agent, prompt, rid } }, 10000);
    if (!r.tab) throw new RemoteError(503, undefined, "failed");
    return String(r.tab);
  }

  /** 开始:连、拉一遍、挂上推送;断了自己重连;走中继时每 30 秒探一次直连。 */
  start() {
    this.stopped = false;
    void this.connect();
    this.pingTimer = setInterval(() => void this.ping(), 20000);
    this.probeTimer = setInterval(() => this.probe(), PROBE_EVERY_MS);
  }

  stop() {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    if (this.pingTimer) clearInterval(this.pingTimer);
    if (this.probeTimer) clearInterval(this.probeTimer);
    for (const off of this.offs) off();
    this.offs = [];
    this.dropSocket();
    this.chan.close();
  }

  /** 走着中继、有直连可试:后台探一次(通了 E2EChannel 自己换过去,onUp 里重新订阅)。
   *  走着中继时顺便在局域网里找一下(2 分钟最多一次):电脑换了 IP 时存的局域网地址永远不通,找到新地址才切得回直连。 */
  probe() {
    if (this.stopped || !this.online()) return;
    const a = this.chan.active;
    if (a?.kind === "relay") this.discover("relay");
    if (shouldProbe(a?.kind, this.chan.candidateRoutes, !!this.cfg.secureOnly)) void this.chan.probeDirect();
  }

  /** 局域网自动发现(mdns.ts):按原因节流,同时只浏览一次;找到新地址时 —— 没连上就马上再试一轮,走着中继就探一次直连。 */
  private lastBrowse = 0;
  private browsing = false;
  private discover(reason: BrowseReason) {
    const find = this.h.discover;
    if (!find || this.stopped || this.browsing) return;
    const now = Date.now();
    if (!shouldBrowse(now, this.lastBrowse, reason)) return;
    this.lastBrowse = now;
    this.browsing = true;
    void find()
      .then((routes) => {
        if (this.stopped) return;
        const added = this.chan.addFound(routes);
        if (!added.length) return;
        if (!this.online()) {
          // 正在排队等下一次重连:别等退避了
          if (!this.busy) this.reconnectNow();
        } else if (this.chan.active?.kind === "relay") void this.chan.probeDirect();
      })
      .catch(() => {})
      .finally(() => (this.browsing = false));
  }

  /** 网络恢复 / 手动「再试一次」:通着就确认一下,断着就别等退避了、马上连。 */
  reconnectNow() {
    if (this.stopped) return;
    if (this.online() && this.ws) {
      void this.resume(0);
      return;
    }
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    this.attempt = 0;
    void this.connect();
  }

  /** 回到前台(App 的 lifecycle / 网页的 visible):离开超过 20 秒直接换新通道(多半是半开的连接,等它超时太慢);
   *  不到 20 秒用 1.5 秒快速问一声。确认通着之前回答按钮置灰。走着中继的顺便探一次直连(换了网络常常就能直连了)。 */
  async resume(awayMs: number) {
    if (this.stopped) return;
    // 回到前台:换了网络 / 电脑换了 IP 都常见,顺便在局域网里找一下(10 秒最多一次)。已经直连着的不用找
    if (!this.online() || this.chan.active?.kind === "relay") this.discover("resume");
    if (!this.online()) return this.reconnectNow();
    this.h.onLink?.(false);
    if (resumeAction(awayMs) === "fresh") {
      // 当前通道扔掉 → onDown → lost() → 立刻重连一轮;状态显示「正在重新连接」,不假装还连着
      this.chan.restart();
      return;
    }
    const ok = await this.chan.check(QUICK_PROBE_MS);
    if (this.stopped) return;
    if (ok) {
      this.h.onLink?.(true);
      this.probe();
    }
    // 没答上来:check 已经扔掉通道,onDown → 重连
  }

  /** 重新拉一遍(回答失败后对一下状态)。 */
  async refresh() {
    try {
      this.h.onAgents(await this.agents());
    } catch {
      /* 断了会走重连 */
    }
  }

  private dropSocket() {
    const ws = this.ws;
    this.ws = undefined;
    if (ws) {
      ws.onopen = ws.onmessage = ws.onclose = null;
      try {
        ws.close();
      } catch {
        /* 已经关了 */
      }
    }
  }

  private setOnline(on: boolean) {
    this.online.set(on);
    if (on) {
      this.everOnline = true;
      this.reasonGen++;
      this.h.onReason?.([]);
      this.h.onState("online");
      this.h.onLink?.(true);
    } else {
      this.h.onLink?.(false);
      this.h.onState(this.everOnline ? "reconnecting" : "connecting");
    }
  }

  private async ping() {
    if (this.stopped || !this.online()) return;
    // 答不上来:check 扔掉通道 → onDown → 重连(别在半开的通道上接着等)
    await this.chan.check(8000);
  }

  /** 401 / 403 的统一处理:返回 true 表示已处理(不走普通重连)。 */
  private authFailed(e: unknown): boolean {
    if (!(e instanceof RemoteError)) return false;
    if (e.status === 426) {
      this.stop();
      this.h.onIncompatible?.(e.code === "phone_too_old" ? "phone" : "desktop");
      return true;
    }
    if (e.status === 401 || e.code === "host_mismatch") {
      this.badKey();
      return true;
    }
    if (e.status === 403 && e.code === "device_denied") {
      this.stop();
      this.h.onDenied(e.computer);
      return true;
    }
    if (e.status === 403) {
      // device_pending(或没写明的 403):等电脑上点允许,每 2 秒再来(电脑推来 allowed 时立刻);device_limited:15 秒后再来
      const limited = e.code === "device_limited";
      this.dropSocket();
      this.setOnline(false);
      this.pending = true;
      this.h.onPending(e.computer, e.check, limited);
      if (this.timer) clearTimeout(this.timer);
      this.timer = setTimeout(
        () => {
          this.timer = undefined;
          void this.connect();
        },
        limited ? 15000 : 2000,
      );
      return true;
    }
    return false;
  }
  private pending = false;

  private badKey() {
    this.stop();
    this.h.onBadKey();
  }

  /** 连续第二次连不上起,每条路探一下原因告诉界面(同一时间只探一轮;连上了就作废)。 */
  private reasonGen = 0;
  private diagnosing = false;
  private explain() {
    if (this.diagnosing || this.attempt < 2) return;
    this.diagnosing = true;
    const gen = this.reasonGen;
    const routes = usable(this.chan.allRoutes, !!this.cfg.secureOnly);
    void Promise.all(routes.map(async (r) => ({ kind: r.kind, reason: await diagnose(r.base, isRelayBase(r.base)) })))
      .then((list) => {
        if (!this.stopped && gen === this.reasonGen && !this.online()) this.h.onReason?.(list);
      })
      .finally(() => (this.diagnosing = false));
  }

  /** 断了:放掉旧连接,按退避排下一次(刚断的第一次立刻)。 */
  private lost() {
    if (this.stopped) return;
    this.dropSocket();
    this.setOnline(false);
    this.explain();
    // 已经连不上了:在局域网里找一下(电脑 DHCP 换了 IP 时,存的局域网地址永远不通;15 秒最多一次)
    if (this.attempt >= 1) this.discover("lost");
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.connect();
    }, backoff(this.attempt++));
  }

  private async connect() {
    if (this.stopped || this.busy) return;
    this.busy = true;
    try {
      await this.chan.ensure();
      // 合并握手:第一帧 state(或等确认后电脑推来的 allowed)里就有电脑名、路线和 agent 快照
      const st = this.chan.takeFirstState() ?? this.takeFresh();
      if (st?.state && st.state !== "allowed") {
        const code = st.state === "denied" ? "device_denied" : st.state === "limited" ? "device_limited" : "device_pending";
        throw new RemoteError(403, st.state, code, undefined, this.chan.pairCheck ?? (typeof st.check === "string" ? st.check : undefined));
      }
      const hello = st?.hello ?? (await this.hello());
      if (st?.routes?.length) {
        const merged = mergeRoutes(this.chan.allRoutes, st.routes);
        this.chan.setRoutes(merged);
        this.h.onRoutes?.(merged);
      }
      if (this.pending) {
        this.pending = false;
        this.attempt = 0;
      }
      this.h.onAllowed();
      this.h.onHello(hello);
      const agents = (st?.agents as ApiAgents | undefined) ?? (await this.agents());
      if (this.stopped) return;
      this.h.onAgents(agents);
      this.openEvents(st?.agents ? st.asig : undefined, false);
      const a = this.chan.active;
      if (a) this.h.onRoute?.(a.kind, false);
    } catch (e) {
      this.busy = false;
      if (this.authFailed(e)) return;
      this.lost();
      return;
    }
    this.busy = false;
  }

  private takeFresh(): StateMsg | undefined {
    const f = this.fresh;
    this.fresh = undefined;
    return f && f.state === "allowed" && f.agents ? f : undefined;
  }

  /** 开事件连接。`have`:手里这份快照的指纹(电脑一样就不重推);`quiet`:换路时用,新的开好了再关旧的,在线状态不动。 */
  private openEvents(have: string | undefined, quiet: boolean) {
    const old = this.ws;
    if (!quiet) this.dropSocket();
    const ws = this.chan.openSocket(`/api/events${have ? `?have=${encodeURIComponent(have)}` : ""}`);
    this.ws = ws;
    ws.onopen = () => {
      this.attempt = 0;
      if (quiet && old && old !== ws) {
        old.onopen = old.onmessage = old.onclose = null;
        old.close();
      }
      this.setOnline(true);
      // 电脑默认把新连接当成「在看」;后台里重连上的要说一声
      if (!this.visible) ws.send(JSON.stringify({ t: "vis", v: false }));
    };
    ws.onmessage = (e) => {
      try {
        const m = JSON.parse(String(e.data));
        if (m && m.t === "agents") this.h.onAgents(m);
      } catch {
        /* 垃圾消息忽略 */
      }
    };
    ws.onclose = () => {
      if (this.ws !== ws) return;
      // 整条通道断了:onDown 已经在处理(别重复)
      if (ws.channelDown) return;
      this.lost();
    };
  }
}
