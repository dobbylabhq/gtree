// 手机连电脑的几条路(局域网 / Tailscale / 中继)和「走哪条」的规矩。纯函数,`node remote/route.test.mjs`。
//
// 2026-12 起电脑上几种方式可以同时开(iOS App 阶段 1,docs/mobile.md 第〇节):配对时记下所有路线,打开时
// 直连(局域网、Tailscale)一起试、中继晚 400ms 再发,谁先完成「加密握手 + 电脑签名」就用谁;走中继时每 30 秒、
// 回到前台时后台探一次直连,通了就无缝切过去(中继越少用越好,第二节第一原则)。
// (2026-11-07 到 2026-12 是三选一,这里只剩「认出是哪条路」;再早的 B13 第 10 步「近的先试」也是类似的想法。)

export type RouteKind = "lan" | "tailscale" | "relay";

export interface Route {
  base: string;
  kind: RouteKind;
}

/** 一条路握手的上限。 */
export const ROUTE_TIMEOUT_MS = 8000;
/** 有直连可试时,中继晚这么久再发(直连在 400ms 内通了就根本不碰中继)。 */
export const RELAY_DELAY_MS = 400;
/** 走中继时多久探一次直连。 */
export const PROBE_EVERY_MS = 30_000;
/** 回到前台:离开超过这么久直接换新通道(手机睡过、网络多半换过,旧连接十有八九是半开的);不到就快速探活一次。 */
export const RESUME_FRESH_AFTER_MS = 20_000;
/** 快速探活的超时(回到前台、切回来时;平时的请求 8 秒)。 */
export const QUICK_PROBE_MS = 1500;

/** 中继地址形如 `https://<中继>/c/<路由令牌>`。 */
export function isRelayBase(base: string): boolean {
  try {
    return /^\/c\/[^/]+$/.test(new URL(base).pathname);
  } catch {
    return false;
  }
}

/** 地址属于哪条路:Tailscale 的 100.64.0.0/10、带 /c/<令牌> 的中继,其余当局域网。 */
export function kindOf(base: string): RouteKind {
  if (isRelayBase(base)) return "relay";
  let host = "";
  try {
    host = new URL(base).hostname;
  } catch {
    return "lan";
  }
  const m = /^(\d+)\.(\d+)\.\d+\.\d+$/.exec(host);
  if (m && +m[1] === 100 && +m[2] >= 64 && +m[2] <= 127) return "tailscale";
  if (/\.ts\.net$/i.test(host)) return "tailscale";
  return "lan";
}

export const isDirect = (k: RouteKind) => k !== "relay";

const ORDER: Record<RouteKind, number> = { lan: 0, tailscale: 1, relay: 2 };

/** 整理一组路线:去掉不像地址的、去重(同一地址留一条)、按 局域网 / Tailscale / 中继 排。种类以地址为准(电脑给的 kind 只作参考)。 */
export function normalizeRoutes(list: readonly { base?: unknown; kind?: unknown }[]): Route[] {
  const out: Route[] = [];
  for (const r of list) {
    if (typeof r?.base !== "string") continue;
    const base = r.base.trim().replace(/\/+$/, "");
    if (!/^https?:\/\/[^/\s]+/.test(base)) continue;
    if (out.some((x) => x.base === base)) continue;
    out.push({ base, kind: kindOf(base) });
  }
  return out.sort((a, b) => ORDER[a.kind] - ORDER[b.kind]);
}

/** 这台手机 / 页面用得了的路:https 网页里不能连 http / ws(混合内容),App 没有这个限制。 */
export function usable(routes: readonly Route[], secureOnly: boolean): Route[] {
  return routes.filter((r) => !secureOnly || r.base.startsWith("https:"));
}

export interface Attempt {
  route: Route;
  /** 从这一轮开始算,多久后发起 */
  delay: number;
}

/** 一轮试哪几条、各自什么时候发:直连立刻一起发;有直连时中继晚 `RELAY_DELAY_MS`,只有中继就立刻发。
 *  `directOnly`:后台探直连(已经走着中继)时只试直连。 */
export function planAttempts(routes: readonly Route[], opts: { secureOnly?: boolean; directOnly?: boolean } = {}): Attempt[] {
  const list = usable(normalizeRoutes(routes), !!opts.secureOnly);
  const direct = list.filter((r) => isDirect(r.kind));
  const relay = opts.directOnly ? [] : list.filter((r) => !isDirect(r.kind));
  return [...direct.map((route) => ({ route, delay: 0 })), ...relay.map((route) => ({ route, delay: direct.length ? RELAY_DELAY_MS : 0 }))];
}

/** 一条路失败的原因(e2e.ts 的 RemoteError.code / status 归成这几类)。 */
export interface Failure {
  status: number;
  code?: string;
}

/** 所有路都没通时报哪一个:版本不兼容 > 连接码不对 / 不是那台电脑 > 其余(够不到)。
 *  单条路的「连接码不对」不算数:局域网 IP 换手后可能是另一台装了 gtree 的电脑,别的路通了就用别的路。 */
export function pickFailure(fails: readonly Failure[]): Failure {
  const rank = (f: Failure) => (f.status === 426 ? 3 : f.status === 401 ? 2 : f.code === "host_mismatch" ? 1 : 0);
  let best: Failure = { status: 0, code: "unreachable" };
  for (const f of fails) if (rank(f) > rank(best)) best = f;
  // 有一条说连接码不对、别的都够不到:多半是电脑换了连接码(或这个 IP 上是别人的电脑) —— 都按「重新扫码」处理
  return best;
}

/** 后台要不要探直连:正走着中继,而且有用得了的直连可试。 */
export function shouldProbe(active: RouteKind | undefined, routes: readonly Route[], secureOnly: boolean): boolean {
  return active === "relay" && usable(normalizeRoutes(routes), secureOnly).some((r) => isDirect(r.kind));
}

/** 回到前台怎么办:离开太久直接换新通道,不久就快速探活。 */
export function resumeAction(awayMs: number): "fresh" | "probe" {
  return awayMs >= RESUME_FRESH_AFTER_MS ? "fresh" : "probe";
}

/** 存下来的路线 + 电脑这次在 state 里给的(验过电脑签名才调):电脑给了就以电脑的为准(局域网 IP 换了、开关变了);
 *  电脑没给(老电脑 / 还没被允许)就留着原来的。 */
export function mergeRoutes(saved: readonly Route[], fromComputer: readonly { base?: unknown; kind?: unknown }[] | undefined): Route[] {
  const fresh = fromComputer ? normalizeRoutes(fromComputer) : [];
  return fresh.length ? fresh : normalizeRoutes(saved);
}
