// 端到端加密通道(约定见 docs/mobile.md 第六节「端到端加密」「几条路同时开」)。所有接口请求和 WS 都复用这一条 WS:`<基址>/__e2e__`。
//
// 线上格式以桌面端为准(crates/gtree-remote/src/e2e.rs、server/session.rs;握手 / 帧的固定向量见 e2e-vectors.json,e2e.test.mjs 逐项对拍)。
// 全部是 WS 二进制消息:
//   msg1 手机→电脑 0x01 ‖ P(32) ‖ Np(32)         msg2 电脑→手机 0x02 ‖ D(32) ‖ Nd(32)
//   okm = HKDF-SHA256(X25519(自己私钥, 对方公钥), salt = SHA256("gtree-e2e-salt" ‖ 连接码), info = "gtree-e2e v1" ‖ P ‖ D ‖ Np ‖ Nd)[0..96]
//       = k_c2s ‖ k_s2c ‖ k_conf
//   msg3 手机→电脑 0x03 ‖ HMAC-SHA256(k_conf, "client" ‖ msg1 ‖ msg2)      msg4 电脑→手机 0x04 ‖ HMAC-SHA256(k_conf, "server" ‖ msg1 ‖ msg2)
//   数据帧 0x10 ‖ ChaCha20-Poly1305(密文 ‖ 标签),nonce = 4 字节 0 ‖ 64 位大端计数器(每方向从 0 起、不上线),AAD = 0x10;解不开就断开
//   帧内 UTF-8 JSON:
//     手机→电脑  {t:"hello",device,name,proto,min,key?,sig?,ns?}(握手后第一帧;PROTO 4 起紧跟 msg3 发出,不等 msg4,省一个来回)
//                / {t:"req",id,method,path,headers?,body?(base64)} / {t:"wsopen",id,path} / {t:"ws",id,d} / {t:"wsclose",id}
//     电脑→手机  {t:"state",state,proto,min,check?,host?,routes?,hello?,agents?,asig?}
//                  host = 电脑对这次握手的签名(PROTO 4,见 ident.ts「电脑身份」);allowed 时还带 routes(所有路线)、
//                  hello(电脑名 / 版本 / 语言)、agents(状态快照)和它的指纹 asig —— 手机不再单独 GET /api/hello、/api/agents
//                / {t:"res",id,status,headers} {t:"chunk",id,b(base64)}* {t:"end",id} / {t:"wsopened",id} {t:"wserr",id,message} {t:"ws",id,d|b} {t:"wsclose",id}
//   连接码永远不在网络上传;发出 msg3 后电脑不回 msg4 就断开 = 连接码不对。
//
// **几条路**(2026-12,iOS App 阶段 1):一个 E2EChannel 管着几条路线,每次需要连时按 route.ts 的 `planAttempts` 一起试,
// 谁先完成「握手 + 第一帧 state(电脑签名验过)」用谁,其余关掉。走中继时 `probeDirect()` 后台只试直连,通了就换成它
// (新通道就绪 → `onUp` 通知各方在新通道上重新订阅 → 旧通道等它上面的连接都关了再关),界面不闪、不丢内容。
// 「断了」也走同一套:当前通道断了 → `onDown`;Remote 重新 `ensure()` 一轮,通了同样是 `onUp`,各方重新订阅。
import { Buffer } from "buffer";
import { chacha20poly1305, hkdf, hmac, sha256, x25519 } from "./vendor/noble";
import { RemoteError, wsBase } from "./errors";
import { commit, currentIdentity, pairCheck, sigMessage, verifyHost } from "./ident";
import { normalizeRoutes, pickFailure, planAttempts, ROUTE_TIMEOUT_MS, type Failure, type Route } from "./route";
import { MAX_FOUND, newRoutes } from "./mdns";

const enc = new TextEncoder();
const dec = new TextDecoder();

export const toHex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
export const fromHex = (s: string): Uint8Array => {
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(s.slice(i * 2, i * 2 + 2), 16);
  return out;
};
const cat = (...parts: Uint8Array[]): Uint8Array => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
};

export interface E2EKeys {
  c2s: Uint8Array;
  s2c: Uint8Array;
  conf: Uint8Array;
}

const DATA = 0x10;

/** 握手算出三把密钥(导出来给测试向量对拍用)。msg1 / msg2 是带类型字节的整条消息。 */
export function deriveKeys(shared: Uint8Array, code: string, msg1: Uint8Array, msg2: Uint8Array): E2EKeys {
  const salt = sha256(enc.encode("gtree-e2e-salt" + code));
  const info = cat(enc.encode("gtree-e2e v1"), msg1.slice(1, 33), msg2.slice(1, 33), msg1.slice(33, 65), msg2.slice(33, 65));
  const okm = hkdf(sha256, shared, salt, info, 96);
  return { c2s: okm.slice(0, 32), s2c: okm.slice(32, 64), conf: okm.slice(64, 96) };
}
export const confirmMac = (kc: Uint8Array, role: "client" | "server", msg1: Uint8Array, msg2: Uint8Array): Uint8Array => hmac(sha256, kc, cat(enc.encode(role), msg1, msg2));
export function nonceOf(n: number): Uint8Array {
  const b = new Uint8Array(12);
  new DataView(b.buffer).setBigUint64(4, BigInt(n));
  return b;
}
/** 数据帧:0x10 ‖ 密文 ‖ 标签。 */
export const sealFrame = (key: Uint8Array, n: number, plain: Uint8Array): Uint8Array => cat(Uint8Array.of(DATA), chacha20poly1305(key, nonceOf(n), Uint8Array.of(DATA)).encrypt(plain));
export const openFrame = (key: Uint8Array, n: number, data: Uint8Array): Uint8Array => {
  if (data[0] !== DATA) throw new Error("not a data frame");
  return chacha20poly1305(key, nonceOf(n), Uint8Array.of(DATA)).decrypt(data.slice(1));
};

export interface E2EResponse {
  status: number;
  headers: Record<string, string>;
  body: Uint8Array;
}

/** 通道上的一条 WS(给 Remote / RemoteTerm 用,接口和浏览器的 WebSocket 一致的那一小部分)。 */
export interface ChanSocket {
  readyState: number;
  onopen: (() => void) | null;
  onmessage: ((e: { data: string }) => void) | null;
  onclose: (() => void) | null;
  /** 电脑拒绝开这条 WS 时的 HTTP 状态码(`wserr` 带的;404 = 电脑上没有这个终端:标签关了 / gtree 重启过)。在 onclose 里看 */
  rejected?: number;
  /** 这条 WS 是因为整条通道断了才关的(不是电脑那头单独关了它):通道重新通了会发 `onUp`,在那里重新订阅,别自己另起重连 */
  channelDown?: boolean;
  send(d: string): void;
  close(): void;
}

interface Pending {
  resolve: (r: E2EResponse) => void;
  reject: (e: unknown) => void;
  status: number;
  headers: Record<string, string>;
  chunks: Uint8Array[];
}

/** 通道里应用协议的版本号(和电脑 gtree-remote `e2e::PROTO` 一起改;握手后第一帧 hello / state 里互相告诉对方)。
 *  1 = 2026-11-07 之前(没有版本号);2 = 回答授权带指纹、地址带 `a=`、回应体分块;
 *  3 = hello 带设备签名(key / sig / ns),校验码由这次握手派生、两边各自算;
 *  4 = state 带电脑签名、所有路线、电脑名 / 版本 / 语言和 agent 快照(合并握手);hello 紧跟 msg3。 */
export const PROTO = 4;
/** 电脑至少要是几;比这个旧就提示「升级电脑上的 gtree」。电脑太旧的那几项都能降级用(没有指纹就不给按钮,没有快照就单独请求),所以现在是 1。 */
export const MIN_PEER_PROTO = 1;
/** 电脑从这个版本起两边各自由握手算校验码(B13 第 5 步②);更老的电脑只会给它自己按设备 id 算的码。 */
export const PROTO_SESSION_CHECK = 3;
/** 等电脑回第一帧 state 的上限(老电脑也会回,只是不带版本号)。 */
const STATE_WAIT_MS = 5000;
/** 换了路之后,旧通道上的连接都关了就关它;最多留这么久。 */
const DRAIN_MAX_MS = 10_000;

/** 电脑在 state 里给的版本号 → 兼不兼容。没带 = 老电脑 = 1。 */
export function desktopTooOld(state: { proto?: unknown }): boolean {
  const p = typeof state.proto === "number" ? state.proto : 1;
  return p < MIN_PEER_PROTO;
}

/** 电脑的 state(第一帧和之后的变化都是它)。 */
export interface StateMsg {
  t: "state";
  state?: string;
  proto?: number;
  min?: number;
  check?: string;
  host?: unknown;
  routes?: { kind?: string; base?: string }[];
  hello?: { name?: string; version?: string; lang?: string };
  agents?: unknown;
  asig?: string;
}

type Frame = { t: string; id: string; status?: number; headers?: Record<string, string>; b?: string; d?: string; message?: string; error?: string; proto?: number } & Record<string, unknown>;

/** 一条路上建好的一条加密连接。 */
class Transport {
  sendN = 0;
  recvN = 0;
  pending = new Map<string, Pending>();
  socks = new Map<string, ChanSocketImpl>();
  /** 第一帧 state(握手的一部分,Remote 用它代替单独的 hello / agents 请求) */
  first: StateMsg | undefined;
  /** 最近一帧 state */
  last: StateMsg | undefined;
  /** 这次握手手机自己算的配对校验码(电脑够新、hello 签了名时才有) */
  check: string | undefined;
  /** 验过的电脑指纹(老电脑没有) */
  hostFp: string | undefined;
  closed = false;
  draining = false;
  onState: ((m: StateMsg) => void) | undefined;
  onClosed: (() => void) | undefined;
  constructor(
    readonly ws: WebSocket,
    readonly keys: E2EKeys,
    readonly route: Route,
  ) {}

  send(obj: object) {
    if (this.closed || this.ws.readyState !== 1) return;
    this.ws.send(sealFrame(this.keys.c2s, this.sendN++, enc.encode(JSON.stringify(obj))) as unknown as BufferSource);
  }

  /** 解一帧;解不开(乱序 / 重放 / 篡改)返回 undefined,调用方断开。 */
  open(data: ArrayBuffer | string): Frame | undefined | null {
    if (typeof data === "string") return undefined;
    let plain: Uint8Array;
    try {
      plain = openFrame(this.keys.s2c, this.recvN, new Uint8Array(data));
    } catch {
      return undefined;
    }
    this.recvN++;
    try {
      return JSON.parse(dec.decode(plain)) as Frame;
    } catch {
      return null; // 解得开但不是 JSON:忽略这一帧
    }
  }

  dispatch(m: Frame) {
    if (m.t === "state") {
      this.last = m as unknown as StateMsg;
      this.onState?.(this.last);
    } else if (m.t === "res") {
      const p = this.pending.get(m.id);
      if (p) {
        p.status = m.status ?? 0;
        p.headers = Object.fromEntries(Object.entries(m.headers ?? {}).map(([k, v]) => [k.toLowerCase(), v]));
      }
    } else if (m.t === "chunk") this.pending.get(m.id)?.chunks.push(new Uint8Array(Buffer.from(m.b ?? "", "base64")));
    else if (m.t === "end") {
      const p = this.pending.get(m.id);
      if (p) {
        this.pending.delete(m.id);
        p.resolve({ status: p.status, headers: p.headers, body: cat(...p.chunks) });
      }
    } else if (m.t === "wsopened") this.socks.get(m.id)?.opened();
    else if (m.t === "ws") this.socks.get(m.id)?.deliver(m.d ?? (m.b ? new TextDecoder().decode(Buffer.from(m.b, "base64")) : ""));
    else if (m.t === "wsclose" || m.t === "wserr") this.socks.get(m.id)?.closedByPeer(m.t === "wserr" && typeof m.status === "number" ? m.status : undefined);
    else if (m.t === "error") this.kill();
  }

  /** 整条断开:进行中的请求失败、上面的 WS 都收到 close。`down` = 标成「通道断了」(等 onUp 重新订阅);
   *  换路后清理旧通道时是 false:还留在上面的连接没跟着换过去,让它们按自己的规矩重连。 */
  kill(down = true) {
    if (this.closed) return;
    this.closed = true;
    try {
      this.ws.onclose = null;
      this.ws.close();
    } catch {
      /* 已关 */
    }
    for (const p of this.pending.values()) p.reject(new RemoteError(0, "channel closed"));
    this.pending.clear();
    for (const s of [...this.socks.values()]) s.closedByPeer(undefined, down);
    this.onClosed?.();
  }

  /** 换路后的旧通道:上面没有连接了就关。 */
  idle(): boolean {
    return this.pending.size === 0 && this.socks.size === 0;
  }
}

/** 一次尝试:可以中途放弃(别的路先通了)。 */
interface Attempt {
  promise: Promise<Transport>;
  abort: () => void;
}

export class E2EChannel {
  private cur: Transport | undefined;
  private ready: Promise<void> | undefined;
  private probing: Promise<boolean> | undefined;
  /** 在途的几轮 race 的中止函数:`close()` 时一起停掉(含还没到点的中继定时器),免得关了之后又接上一条没人管的连接。 */
  private races = new Set<() => void>();
  /** 每次 `close()` 加一:在途的 ensure / probeDirect 回来时代数变了就不接(新连接直接 kill)。 */
  private epoch = 0;
  private seq = 0;
  /** 配对校验码:这次连接的握手派生、手机自己算的(电脑够新时才有;等待页显示它,不显示电脑给的)。 */
  pairCheck: string | undefined;
  /** 每条路最近一次失败的原因(全都没通时诊断用) */
  lastFailures: { route: Route; failure: Failure }[] = [];
  /** 通了(第一次、断了又通、换了路)。`switched` = 换路(旧通道还在,上面的连接可以等新的开好了再关)。 */
  private ups = new Set<(route: Route, switched: boolean) => void>();
  /** 当前通道断了(不是自己关的)。 */
  private downs = new Set<() => void>();
  /** 每帧 state(第一帧之后电脑状态变了还会再来,比如等确认 → 允许)。 */
  onState: ((m: StateMsg) => void) | undefined;
  /** 第一次连上时记下电脑指纹(老链接没带 h=):boot 存进配置,之后每条路都按它验。 */
  onPinned: ((fp: string) => void) | undefined;
  private routes: Route[];
  /** 局域网里发现的地址(Bonjour,App 里;mdns.ts):只是「去哪试」的线索,和 routes 一起试,不存;电脑在 state 里给了路线就清掉 */
  private found: Route[] = [];
  /** 钉住的电脑指纹(链接 v2 带的,或第一次连上时记下的)。有它就每条路都要验得过电脑签名。 */
  hostFp: string | undefined;
  private secureOnly: boolean;

  /** `routes`:电脑的几条路(老配置只有一个地址);`secureOnly`:页面本身是 https 的网页时浏览器不许连 http / ws 地址
   *  (混合内容),这时 http 的路不试(App 没有这个限制)。 */
  constructor(
    routes: string | readonly Route[],
    private code: string,
    private device?: string,
    private deviceName?: string,
    secureOnly = false,
    hostFp?: string,
  ) {
    this.routes = normalizeRoutes(typeof routes === "string" ? [{ base: routes }] : routes);
    this.secureOnly = secureOnly;
    this.hostFp = hostFp?.toLowerCase();
  }

  /** 现在走的是哪条路(没通时 undefined)。 */
  get active(): Route | undefined {
    return this.cur && !this.cur.closed ? this.cur.route : undefined;
  }

  /** 连的是哪条路(通着就是当前那条,否则是第一条)。 */
  get routeInfo(): Route {
    return this.active ?? this.routes[0] ?? { base: "", kind: "lan" };
  }

  get allRoutes(): Route[] {
    return this.routes.slice();
  }

  /** 换一组路线(电脑在 state 里给了新的;下次连 / 探的时候用)。电脑给的以它为准,发现的线索清掉。 */
  setRoutes(routes: readonly Route[]) {
    const n = normalizeRoutes(routes);
    if (n.length) {
      this.routes = n;
      this.found = [];
    }
  }

  /** 并进局域网里发现的地址(mdns.ts 已经筛过:名字对得上、私有 IPv4)。返回新加的(已有的不算)。 */
  addFound(routes: readonly Route[]): Route[] {
    const add = newRoutes([...this.routes, ...this.found], normalizeRoutes(routes));
    if (add.length) this.found = [...add, ...this.found].slice(0, MAX_FOUND);
    return add;
  }

  /** 这一轮会试的所有路:存下的 + 发现的。 */
  get candidateRoutes(): Route[] {
    return normalizeRoutes([...this.routes, ...this.found]);
  }

  get online(): boolean {
    return !!this.active;
  }

  /** 本地缓存按「哪台电脑」分开用的标记:由连接码单向算出(换连接码 = 换标记,旧缓存自然不再用)。不上网。 */
  get cacheScope(): string {
    return cacheScopeOf(this.code);
  }

  onUp(fn: (route: Route, switched: boolean) => void): () => void {
    this.ups.add(fn);
    return () => this.ups.delete(fn);
  }
  onDown(fn: () => void): () => void {
    this.downs.add(fn);
    return () => this.downs.delete(fn);
  }

  /** 拿走这条通道的第一帧 state(只给一次:之后再 ensure 拿到的是同一条通道,快照已经旧了,要自己请求)。 */
  takeFirstState(): StateMsg | undefined {
    const t = this.cur;
    if (!t || t.closed) return undefined;
    const s = t.first;
    t.first = undefined;
    return s;
  }

  /** 最近一帧 state(等确认时看是不是已经被允许了)。 */
  lastState(): StateMsg | undefined {
    return this.cur && !this.cur.closed ? this.cur.last : undefined;
  }

  /** 通着就直接返回;没通就几条路一起试一轮(同时只有一轮)。都不通 → 抛 RemoteError(连接码不对 401 / 版本 426 / 其余 0)。 */
  ensure(): Promise<void> {
    if (this.cur && !this.cur.closed) return Promise.resolve();
    if (this.ready) return this.ready;
    const ep = this.epoch;
    const p = this.race(false).then((t) => {
      if (ep !== this.epoch) {
        t.kill();
        throw new RemoteError(0, "channel closed");
      }
      this.adopt(t, false);
    });
    this.ready = p;
    const clear = () => {
      if (this.ready === p) this.ready = undefined;
    };
    p.then(clear, clear);
    return p;
  }

  /** 走着中继时后台只试直连,通了就换过去(各方在 onUp 里重新订阅)。返回是否换了。没走中继 / 没有直连可试时什么都不做。 */
  probeDirect(): Promise<boolean> {
    if (this.probing) return this.probing;
    const t = this.cur;
    if (!t || t.closed || t.route.kind !== "relay") return Promise.resolve(false);
    if (!planAttempts(this.candidateRoutes, { secureOnly: this.secureOnly, directOnly: true }).length) return Promise.resolve(false);
    const ep = this.epoch;
    const p = this.race(true)
      .then((nt) => {
        if (ep !== this.epoch) {
          nt.kill();
          return false;
        }
        if (this.cur !== t || t.closed) {
          // 探的时候中继那条断了:新的直接接上(和断线重连一样)
          if (!this.cur || this.cur.closed) {
            this.adopt(nt, false);
            return true;
          }
          nt.kill();
          return false;
        }
        this.adopt(nt, true);
        return true;
      })
      .catch(() => false);
    this.probing = p;
    void p.finally(() => {
      if (this.probing === p) this.probing = undefined;
    });
    return p;
  }

  /** 回到前台、不确定还通不通时:在当前通道上快速问一声(默认 1.5 秒),答不上来就当断了(各方走 onDown → 重连)。 */
  async check(timeoutMs: number): Promise<boolean> {
    const t = this.cur;
    if (!t || t.closed) return false;
    try {
      const r = await this.requestOn(t, "GET", "/api/hello", {}, timeoutMs);
      // 只有 2xx / 3xx 算通:401 / 403 / 5xx 说明这条通道上已经不是能用的会话了,照「答不上来」处理
      if (r.status >= 200 && r.status < 400) return true;
      if (this.cur === t) this.drop(t);
      return false;
    } catch {
      if (this.cur === t) this.drop(t);
      return false;
    }
  }

  /** 不问了,直接扔掉当前通道(离开很久回到前台:多半是半开的连接,等它超时太慢)。各方收到 onDown。 */
  restart() {
    const t = this.cur;
    if (t && !t.closed) this.drop(t);
  }

  /** 新通道就位。`switched`:换路(旧通道等上面的连接都关了再关,最多 DRAIN_MAX_MS)。 */
  private adopt(t: Transport, switched: boolean) {
    const old = this.cur;
    this.cur = t;
    this.pairCheck = t.check;
    t.onState = (m) => this.onState?.(m);
    t.onClosed = () => {
      if (this.cur === t) this.lost(t);
    };
    if (old && old !== t && !old.closed) {
      if (switched) this.drain(old);
      else old.kill();
    }
    if (t.hostFp && !this.hostFp) {
      this.hostFp = t.hostFp;
      this.onPinned?.(t.hostFp);
    }
    for (const f of [...this.ups]) f(t.route, switched);
  }

  private drain(t: Transport) {
    t.draining = true;
    t.onClosed = undefined;
    const started = Date.now();
    const tick = () => {
      if (t.closed) return;
      if (t.idle() || Date.now() - started > DRAIN_MAX_MS) return t.kill(false);
      setTimeout(tick, 200);
    };
    setTimeout(tick, 200);
  }

  private drop(t: Transport) {
    t.kill(); // onClosed → lost
  }

  private lost(t: Transport) {
    if (this.cur !== t) return;
    this.cur = undefined;
    this.pairCheck = undefined;
    for (const f of [...this.downs]) f();
  }

  /** 一轮:按 planAttempts 的时间表发起,第一条成功的赢,其余放弃;都失败按 pickFailure 报。 */
  private race(directOnly: boolean): Promise<Transport> {
    const plan = planAttempts(this.candidateRoutes, { secureOnly: this.secureOnly, directOnly });
    if (!plan.length) return Promise.reject(new RemoteError(0, "no usable address", "unreachable"));
    return new Promise<Transport>((resolve, reject) => {
      let done = false;
      let left = plan.length;
      const fails: { route: Route; failure: Failure }[] = [];
      const running = new Set<Attempt>();
      const timers: ReturnType<typeof setTimeout>[] = [];
      const finish = () => {
        this.races.delete(abortRace);
        for (const tm of timers) clearTimeout(tm);
        for (const a of running) a.abort();
        running.clear();
      };
      const abortRace = () => {
        if (done) return;
        done = true;
        finish();
        reject(new RemoteError(0, "channel closed"));
      };
      this.races.add(abortRace);
      const failOne = (route: Route, f: Failure) => {
        fails.push({ route, failure: f });
        if (--left === 0 && !done) {
          done = true;
          finish();
          if (!directOnly) this.lastFailures = fails;
          const best = pickFailure(fails.map((x) => x.failure));
          reject(new RemoteError(best.status, `all routes failed (${fails.map((x) => `${x.route.kind}:${x.failure.code ?? x.failure.status}`).join(", ")})`, best.code));
        }
      };
      for (const a of plan) {
        timers.push(
          setTimeout(() => {
            if (done) return void --left;
            const at = this.attempt(a.route);
            running.add(at);
            at.promise.then(
              (t) => {
                running.delete(at);
                if (done) return t.kill();
                done = true;
                finish();
                if (!directOnly) this.lastFailures = [];
                resolve(t);
              },
              (e: unknown) => {
                running.delete(at);
                const re = e instanceof RemoteError ? e : new RemoteError(0, String(e));
                failOne(a.route, { status: re.status, code: re.code });
              },
            );
          }, a.delay),
        );
      }
    });
  }

  /** 一条路:握手(msg3 后面紧跟 hello)→ 等第一帧 state → 核对版本和电脑签名。 */
  private attempt(route: Route): Attempt {
    let ws: WebSocket | undefined;
    let aborted = false;
    let fail: ((e: RemoteError) => void) | undefined;
    const promise = new Promise<Transport>((resolve, reject) => {
      const sk = x25519.utils.randomSecretKey();
      // Np 是对 Ns 的承诺(Ns 握手后在 hello 里亮出,两边由它算校验码);老电脑只当它是随机数
      const ns = crypto.getRandomValues(new Uint8Array(32));
      const msg1 = cat(Uint8Array.of(1), x25519.getPublicKey(sk), commit(ns));
      let phase: "msg2" | "msg4" | "state" | "done" = "msg2";
      let keys: E2EKeys | undefined;
      let msg2: Uint8Array = new Uint8Array(0);
      let t: Transport | undefined;
      let signed = false;
      let early: (ArrayBuffer | string)[] = [];
      try {
        ws = new WebSocket(`${wsBase(route.base)}/__e2e__`);
      } catch (e) {
        return reject(new RemoteError(0, String(e)));
      }
      const sock = ws;
      sock.binaryType = "arraybuffer";
      let timer: ReturnType<typeof setTimeout> | undefined;
      fail = (err: RemoteError) => {
        if (phase === "done") return;
        phase = "done";
        if (timer) clearTimeout(timer);
        reject(err);
        sock.onclose = sock.onmessage = null;
        try {
          sock.close();
        } catch {
          /* 已关 */
        }
      };
      timer = setTimeout(() => fail?.(new RemoteError(0, "handshake timeout")), ROUTE_TIMEOUT_MS);
      sock.onopen = () => sock.send(msg1 as unknown as BufferSource);
      const onState = (m: Frame) => {
        if (!t) return;
        if (m.t === "error" && m.error === "phone_too_old") return fail?.(new RemoteError(426, "phone too old", "phone_too_old"));
        // 签名不对(钥匙坏了 / 被中间人改过):这条路算失败
        if (m.t === "error" && m.error === "bad_signature") return fail?.(new RemoteError(0, "device signature rejected", "bad_signature"));
        if (m.t === "error") return fail?.(new RemoteError(0, String(m.error ?? "error")));
        if (m.t !== "state") return;
        const st = m as unknown as StateMsg;
        if (desktopTooOld(st)) return fail?.(new RemoteError(426, "desktop too old", "desktop_too_old"));
        // 电脑签名:带了就必须验得过;钉了指纹的话没带也不行(不许降级成「不验」)
        if (st.host !== undefined || this.hostFp) {
          const fp = verifyHost(msg1, msg2, st.host, this.hostFp);
          if (!fp) return fail?.(new RemoteError(0, "host signature mismatch", "host_mismatch"));
          t.hostFp = fp;
        }
        // 签了名、电脑也够新:两边由这次握手各自算;没签名时电脑给的是按设备 id 算的老码,用电脑的
        if (signed && typeof st.proto === "number" && st.proto >= PROTO_SESSION_CHECK) t.check = pairCheck(t.keys.conf, msg1, msg2, ns);
        t.first = st;
        t.last = st;
        done(t);
      };
      const done = (tr: Transport) => {
        if (phase === "done") return;
        phase = "done";
        if (timer) clearTimeout(timer);
        if (aborted) return tr.kill();
        // 之后的帧交给通道
        sock.onmessage = (e: MessageEvent) => {
          const m = tr.open(e.data as ArrayBuffer | string);
          if (m === undefined) return tr.kill();
          if (m) tr.dispatch(m);
        };
        sock.onclose = () => tr.kill();
        resolve(tr);
      };
      const handle = (data: ArrayBuffer | string) => {
        if (phase === "state") {
          const m = t!.open(data);
          if (m === undefined) return fail?.(new RemoteError(0, "bad frame"));
          if (m) onState(m);
          return;
        }
        if (typeof data === "string") return fail?.(new RemoteError(0, "bad handshake"));
        const m = new Uint8Array(data);
        if (phase === "msg2" && m[0] === 2 && m.length === 65) {
          msg2 = m;
          keys = deriveKeys(x25519.getSharedSecret(sk, m.slice(1, 33)), this.code, msg1, msg2);
          const k = keys;
          sock.send(cat(Uint8Array.of(3), confirmMac(k.conf, "client", msg1, msg2)) as unknown as BufferSource);
          phase = "msg4";
          t = new Transport(sock, k, route);
          // msg3 后面紧跟 hello(不等 msg4,省一个来回);签名是异步的,签好就发 —— 这期间电脑还在验 msg3
          const tr = t;
          void this.hello(msg1, msg2, ns).then((h) => {
            signed = h.signed;
            tr.send(h.msg);
          });
        } else if (phase === "msg4" && m[0] === 4 && keys) {
          const want = cat(Uint8Array.of(4), confirmMac(keys.conf, "server", msg1, msg2));
          if (toHex(m) !== toHex(want)) return fail?.(new RemoteError(401, "confirm mismatch", "e2e_bad_key"));
          phase = "state";
          // 老电脑(没有版本号以前的)可能不回 state:等一会儿还没有就照旧算通了
          if (timer) clearTimeout(timer);
          timer = setTimeout(() => {
            if (t && phase === "state") done(t);
          }, STATE_WAIT_MS);
          const q = early;
          early = [];
          for (const d of q) handle(d);
        } else if (phase === "msg4" && m[0] === DATA) {
          // 电脑回 msg4 之前不会发数据帧;万一顺序乱了先攒着
          early.push(data);
        } else fail?.(new RemoteError(0, "unexpected handshake message"));
      };
      sock.onmessage = (e: MessageEvent) => {
        try {
          handle(e.data as ArrayBuffer | string);
        } catch (err) {
          fail?.(new RemoteError(0, String(err)));
        }
      };
      sock.onclose = () => {
        // 发出确认(msg3)之后电脑直接断开 = 电脑验不过我的确认 = 连接码不对
        fail?.(phase === "msg4" ? new RemoteError(401, "closed after confirm", "e2e_bad_key") : new RemoteError(0, phase === "state" ? "closed before state" : "closed before handshake"));
      };
      sock.onerror = () => {
        /* 紧跟着会 close */
      };
    });
    return {
      promise,
      abort: () => {
        aborted = true;
        fail?.(new RemoteError(0, "aborted"));
      },
    };
  }

  /** 握手后的第一帧:设备 id / 名字 / 协议版本;有钥匙就对这次握手签名(电脑验过才认这台手机)。 */
  private async hello(msg1: Uint8Array, msg2: Uint8Array, ns: Uint8Array): Promise<{ msg: Record<string, unknown>; signed: boolean }> {
    const ident = await currentIdentity();
    const device = this.device || ident?.id || "";
    const m: Record<string, unknown> = { t: "hello", device, name: this.deviceName ?? "", proto: PROTO, min: MIN_PEER_PROTO };
    if (ident) {
      try {
        const sig = await ident.sign(sigMessage(msg1, msg2, device));
        Object.assign(m, { key: toHex(ident.pub), sig: toHex(sig), ns: toHex(ns) });
        return { msg: m, signed: true };
      } catch {
        /* 签不了:按旧手机连(电脑过渡期照样认) */
      }
    }
    return { msg: m, signed: false };
  }

  close() {
    this.epoch++;
    for (const abort of [...this.races]) abort();
    const t = this.cur;
    this.cur = undefined;
    if (t) {
      t.onClosed = undefined;
      t.kill();
    }
  }

  /** 发一个请求,等完整的响应。 */
  async request(method: string, path: string, opts: { body?: string; headers?: Record<string, string> } = {}, timeoutMs = 8000): Promise<E2EResponse> {
    await this.ensure();
    const t = this.cur;
    if (!t || t.closed) throw new RemoteError(0, "channel closed");
    return this.requestOn(t, method, path, opts, timeoutMs);
  }

  private requestOn(t: Transport, method: string, path: string, opts: { body?: string; headers?: Record<string, string> }, timeoutMs: number): Promise<E2EResponse> {
    const id = String(++this.seq);
    return new Promise<E2EResponse>((resolve, reject) => {
      const timer = setTimeout(() => {
        t.pending.delete(id);
        reject(new RemoteError(0, "timeout"));
      }, timeoutMs);
      t.pending.set(id, {
        resolve: (r) => {
          clearTimeout(timer);
          resolve(r);
        },
        reject: (e) => {
          clearTimeout(timer);
          reject(e);
        },
        status: 0,
        headers: {},
        chunks: [],
      });
      t.send({ t: "req", id, method, path, headers: opts.headers ?? {}, ...(opts.body != null ? { body: Buffer.from(opts.body).toString("base64") } : {}) });
    });
  }

  /** 开一条通道里的 WS(接口:onopen / onmessage / onclose / send / close)。开在当前通道上;通道还没通就等它通。 */
  openSocket(path: string): ChanSocket {
    const id = String(++this.seq);
    let t: Transport | undefined;
    const s = new ChanSocketImpl(
      (obj) => t?.send({ ...obj, id }),
      () => t?.socks.delete(id),
    );
    this.ensure().then(
      () => {
        if (s.readyState === 3) return;
        t = this.cur;
        if (!t || t.closed) return s.closedByPeer(undefined, true);
        t.socks.set(id, s);
        t.send({ t: "wsopen", id, path }); // 电脑回 wsopened 才算开了
      },
      () => s.closedByPeer(undefined, true),
    );
    return s;
  }
}

export class ChanSocketImpl implements ChanSocket {
  readyState = 0;
  rejected?: number;
  channelDown?: boolean;
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(
    private out: (o: object) => void,
    private forget: () => void,
  ) {}
  opened() {
    if (this.readyState !== 0) return;
    this.readyState = 1;
    this.onopen?.();
  }
  deliver(d: string) {
    this.onmessage?.({ data: d });
  }
  closedByPeer(rejected?: number, channelDown = false) {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.rejected = rejected;
    this.channelDown = channelDown;
    this.forget();
    this.onclose?.();
  }
  send(d: string) {
    if (this.readyState === 1) this.out({ t: "ws", d });
  }
  close() {
    if (this.readyState === 3) return;
    this.readyState = 3;
    // 还没回 wsopened 的也告诉电脑一声(不然电脑那头开好了没人关);还没发出 wsopen 的,out 是空操作
    this.out({ t: "wsclose" });
    this.forget();
  }
}

/** 见 [`E2EChannel.cacheScope`]。 */
export function cacheScopeOf(code: string): string {
  const h = sha256(new TextEncoder().encode(`gtree-tl-cache\u0000${code}`));
  return Array.from(h.slice(0, 8), (x) => x.toString(16).padStart(2, "0")).join("");
}
