// 配对链接:怎么从扫到 / 粘贴的链接里拿出连接码、电脑指纹和几条路,以及连接码在地址栏里留不留。纯函数,`node remote/link.test.mjs`。
//
// 链接的几种样子(docs/mobile.md 第六节「几条路同时开」):
//   App 链接 v2(2026-12)  gtree://pair?k=<连接码>&v=2&h=<电脑指纹>&lan=<ip:端口>&ts=<ip:端口>&relay=<中继主机>
//   网页链接 v2            <主页面>#k=<连接码>&v=2&h=…&lan=…&ts=…&relay=…(都在 # 后面,不发给任何服务器;老网页只认 k)
//   Universal Link(阶段 2 备好,还没启用)  https://<网站>/pair#k=<连接码>&v=2&h=…&lan=…&ts=…&relay=…:参数和 App 链接一样、
//                          都在 # 后面;装了 App 的 iPhone 由系统交给 App,没装的打开网站上的说明页。路径就是 `/pair`,
//                          网站本身不是一条路线(只用参数里的几条)
//   老链接                 http://<ip:端口>/#k=…、https://<中继>/c/<令牌>/#k=…、https://<中继>/?r=<令牌>#k=…、
//                          静态站 <站>/#r=<中继>&t=<令牌>&k=…;可行性验证时的 gtree://pair?l=<编码后的网页链接>
// relay 只写主机时是 https,接口在 `https://<主机>/c/<路由令牌>`,令牌由连接码算出(和电脑 tunnel::route_token 一样)。
//
// 连接码在地址栏里留不留(2026-11-07 用户定):iPhone 上从主屏幕图标打开的网页和 Safari 不共用存储,
// 「添加到主屏幕」记下的是**当时地址栏里的地址** —— 读完连接码就抹掉的话,主屏幕图标打开只能「粘贴连接地址」。
// 所以 iPhone 的 Safari 里(还没添加到主屏幕)把连接信息留在地址里;从主屏幕打开的(standalone)读完存进自己的存储再抹掉;
// 其他浏览器 / 安卓照旧读完就抹(安全审查 M4 前就这么做:地址栏、历史记录里别留连接码)。App 里没有地址栏,不涉及。
import { sha256 } from "./vendor/noble";
import { normalizeRoutes, type Route } from "./route";

export interface LaunchEnv {
  /** 页面所在目录(host.js 的 launch.read 给的) */
  origin: string;
  hash: string;
  /** iPhone / iPad 的浏览器 */
  ios?: boolean;
  /** 从主屏幕图标打开的(display-mode: standalone / navigator.standalone) */
  standalone?: boolean;
}

/** iPhone 的 Safari、还没从主屏幕打开:连接信息留在地址里,好让「添加到主屏幕」带上它。 */
export function keepLinkInAddress(launch: LaunchEnv | null): boolean {
  return !!launch?.ios && !launch.standalone;
}

/** 地址 # 后面只留连接相关的参数(k / r / t,v2 的 v / h / lan / ts / relay),推送带来的 open / tab 这类一次性的去掉。没有 k 返回 ""。 */
export function linkHash(hash: string): string {
  const parts = hash
    .replace(/^#/, "")
    .split("&")
    .filter((p) => /^(k|r|t|v|h|lan|ts|relay)=/.test(p));
  return parts.some((p) => p.startsWith("k=")) ? `#${parts.join("&")}` : "";
}

/** 要写回地址栏的 #…:连接时记下的 `link` 优先;老版本存的配置没有它时,只有接口和页面同源(直连,或从中继自己的 /c/<令牌>/ 打开)
 *  才能只靠 `#k=` 连上,否则不写(返回 "")。 */
export function addressHash(cfg: { base: string; key: string; link?: string }, origin: string): string {
  if (cfg.link) return cfg.link;
  const norm = (s: string) => s.replace(/\/+$/, "");
  return norm(cfg.base) === norm(origin) ? `#k=${encodeURIComponent(cfg.key)}` : "";
}

const b64url = (b: Uint8Array): string => {
  const A = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  let out = "";
  for (let i = 0; i < b.length; i += 3) {
    const n = (b[i] << 16) | ((b[i + 1] ?? 0) << 8) | (b[i + 2] ?? 0);
    out += A[(n >> 18) & 63] + A[(n >> 12) & 63] + (i + 1 < b.length ? A[(n >> 6) & 63] : "") + (i + 2 < b.length ? A[n & 63] : "");
  }
  return out;
};

/** 路由令牌:`base64url(sha256("gtree-route:" + 连接码))` 前 32 个字符(和电脑 `tunnel::route_token` 一致)。 */
export function routeToken(code: string): string {
  return b64url(sha256(new TextEncoder().encode(`gtree-route:${code}`))).slice(0, 32);
}

const ROUTE_TOKEN = /^[A-Za-z0-9_-]{16,128}$/;
const HOSTPORT = /^[A-Za-z0-9.-]+(:\d{1,5})?$/;
const FP = /^[0-9a-fA-F]{32}$/;

const param = (s: string, k: string): string | null => {
  const m = new RegExp(`[?#&]${k}=([^&#]*)`).exec(s);
  if (!m) return null;
  try {
    return decodeURIComponent(m[1]);
  } catch {
    return null;
  }
};

/** 从链接里读出来的配对信息。 */
export interface Pair {
  key: string;
  /** 主地址(老版本只存这一个;诊断「为什么连不上」也先看它) */
  base: string;
  /** 经中继(页面和接口不同源,下次不能拿页面地址顶替) */
  relay?: boolean;
  /** 所有路线(含 base) */
  routes: Route[];
  /** 电脑指纹(v2 链接带;老链接没有,第一次连上时记下) */
  fp?: string;
  /** 地址 # 后面的连接信息(iPhone Safari 里写回地址栏用) */
  link?: string;
}

/** v2 的路线参数(lan / ts / relay)→ 路线。 */
function v2Routes(q: string, code: string): Route[] {
  const out: { base: string }[] = [];
  for (const k of ["lan", "ts"]) {
    const v = param(q, k);
    if (v && HOSTPORT.test(v)) out.push({ base: `http://${v}` });
  }
  const r = param(q, "relay");
  if (r) {
    const base = /^https?:\/\//.test(r) ? r.replace(/\/+$/, "") : HOSTPORT.test(r) ? `https://${r}` : "";
    if (/^https?:\/\/[A-Za-z0-9.-]+(:\d{1,5})?$/.test(base)) out.push({ base: `${base}/c/${routeToken(code)}` });
  }
  return normalizeRoutes(out);
}

/** 页面带着 # 打开时(网页版)或链接拆好后:`origin` 页面所在目录,`hash` # 后面,`search` ? 后面(中继托管页的 `?r=<令牌>`)。
 *  没有连接码返回 null。 */
export function pairFromPage(origin: string, hash: string, search = ""): Pair | null {
  const k = param(hash, "k");
  if (!k) return null;
  const r = param(hash, "r");
  const tok = param(hash, "t");
  const route = param(search, "r");
  const link = linkHash(hash);
  let base: string;
  let relay = false;
  if (r && tok) {
    base = `${/^https?:\/\//.test(r) ? r : `https://${r}`}`.replace(/\/+$/, "") + `/c/${encodeURIComponent(tok)}`;
    relay = true;
  } else if (route && ROUTE_TOKEN.test(route)) {
    base = `${origin.replace(/\/+$/, "")}/c/${route}`;
    relay = true;
  } else base = origin.replace(/\/+$/, "");
  const v2 = param(hash, "v") === "2";
  const fp = v2 ? param(hash, "h") : null;
  const routes = normalizeRoutes([...(v2 ? v2Routes(hash, k) : []), { base }]);
  return { key: k, base, relay: relay || undefined, routes, fp: fp && FP.test(fp) ? fp.toLowerCase() : undefined, link };
}

/** App 链接 / Universal Link 的参数(`?…` 或 `#…`)→ 配对信息:路线只来自 lan / ts / relay 参数。 */
function pairFromParams(q: string): Pair | null {
  const k = param(q, "k");
  if (!k) return null;
  const routes = v2Routes(q, k);
  if (!routes.length) return null;
  const fp = param(q, "h");
  const first = routes.find((r) => r.kind === "relay") ?? routes[0];
  return { key: k, base: first.base, relay: first.kind === "relay" || undefined, routes, fp: fp && FP.test(fp) ? fp.toLowerCase() : undefined };
}

/** Universal Link:`https://<网站>/pair#…`(连接码和路线都在 # 后面,见文件头)。不是这个样子返回 undefined。 */
const UNIVERSAL = /^https:\/\/[A-Za-z0-9.-]+(:\d{1,5})?\/pair\/?(#[^\s]*)$/i;

/** 扫到 / 粘贴的一段文字 → 配对信息。认 App 链接(gtree://pair?…)、Universal Link(https://<网站>/pair#…)和网页链接;认不出返回 null。 */
export function parsePairLink(text: string): Pair | null {
  const t = text.trim();
  const app = /^gtree:\/\/pair\/?(\?[^\s#]*)/i.exec(t);
  if (app) {
    const q = app[1];
    // 可行性验证时的格式:l = 编码后的网页链接
    const l = param(q, "l");
    if (l) return parsePairLink(l);
    return pairFromParams(q);
  }
  const ul = UNIVERSAL.exec(t);
  if (ul) return pairFromParams(ul[2]);
  const m = /https?:\/\/[^\s#]+#[^\s]*k=[^\s&#]+[^\s]*/.exec(t);
  if (!m) return null;
  const i = m[0].indexOf("#");
  const [full, hash] = [m[0].slice(0, i), m[0].slice(i)];
  // 查询串(中继托管页面的 `?r=<路由令牌>`)单独拿出来,页面地址不带它
  const qi = full.indexOf("?");
  const [page, search] = qi < 0 ? [full, ""] : [full.slice(0, qi), full.slice(qi)];
  // 页面所在目录(去掉文件名和末尾斜杠),和 host.js 的 launch.read 给的 origin 一个样子
  const dir = page.slice(0, page.lastIndexOf("/") + 1).replace(/\/$/, "") || page;
  return pairFromPage(/^https?:\/\/[^/]+$/.test(page) ? page : dir, hash, search);
}
