// 局域网自动发现(iOS App 阶段 2,docs/mobile.md 第〇节):电脑开着「局域网」这条路时在 Bonjour 上注册 `_gtree._tcp`,
// 实例名是由连接码单向算出的短标记(电脑 crates/gtree-remote/src/mdns.rs)。手机局域网地址连不上(电脑 DHCP 换了 IP)、
// 回到前台、走着中继时浏览几秒(原生模块 `Bonjour`,见 discover.ts),名字对得上的那台的地址当成一条局域网路线交给选路。
// 发现出来的地址只是「去哪试」的线索:连上照样走连接码握手、电脑签名、设备签名。纯函数,`node remote/mdns.test.mjs`。
import { hmac, sha256 } from "./vendor/noble";
import type { Route } from "./route";

export const MDNS_SERVICE = "_gtree._tcp";
/** 一次浏览多久(找到了提前回来)。 */
export const BROWSE_MS = 3000;
/** 一次最多并进几条(局域网里有人乱广播同名服务时,别让手机去试一大堆地址)。 */
export const MAX_FOUND = 4;

const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

/** `HMAC-SHA256(连接码, "gtree-mdns v1")` 前 8 字节十六进制(和电脑 `mdns::marker` 一致,mdns-vectors.json 对拍)。 */
export function mdnsMarker(code: string): string {
  const enc = new TextEncoder();
  return hex(hmac(sha256, enc.encode(code), enc.encode("gtree-mdns v1")).slice(0, 8));
}

/** 实例名是不是这个标记:一样,或者被 mDNSResponder 自动改名成「标记 (2)」。 */
export function nameMatches(name: string, marker: string): boolean {
  if (name === marker) return true;
  return name.startsWith(`${marker} (`) && name.endsWith(")");
}

/** 私有 IPv4(10/8、172.16/12、192.168/16、169.254/16):局域网里谁都能广播同名服务,只认局域网地址,
 *  不让手机被一条广播引去连公网上随便哪台机器。IPv6 不要(链路本地地址要带网卡号,网页 / WS 地址里写不了)。 */
export function isPrivateV4(ip: string): boolean {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(ip);
  if (!m) return false;
  const [a, b, c, d] = m.slice(1).map(Number);
  if ([a, b, c, d].some((x) => x > 255)) return false;
  return a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168) || (a === 169 && b === 254);
}

export interface FoundService {
  name: string;
  port: number;
  addrs: string[];
}

/** 浏览结果 → 局域网路线:名字对得上、端口合法、私有 IPv4;去重,最多 `MAX_FOUND` 条。 */
export function routesFromFound(found: readonly FoundService[], marker: string): Route[] {
  const out: Route[] = [];
  for (const f of found) {
    if (!f || typeof f.name !== "string" || !nameMatches(f.name, marker)) continue;
    const port = Number(f.port);
    if (!Number.isInteger(port) || port < 1 || port > 65535) continue;
    for (const ip of Array.isArray(f.addrs) ? f.addrs : []) {
      if (typeof ip !== "string" || !isPrivateV4(ip)) continue;
      const base = `http://${ip}:${port}`;
      if (!out.some((r) => r.base === base)) out.push({ base, kind: "lan" });
      if (out.length >= MAX_FOUND) return out;
    }
  }
  return out;
}

/** 现有路线里还没有的那几条(按地址比)。 */
export function newRoutes(existing: readonly Route[], found: readonly Route[]): Route[] {
  const known = new Set(existing.map((r) => r.base));
  return found.filter((r) => !known.has(r.base));
}

/** 为什么浏览:连不上(重连一轮失败后)/ 回到前台 / 走着中继。 */
export type BrowseReason = "lost" | "resume" | "relay";
/** 每种原因两次浏览至少隔多久:连不上 15 秒(退避本身最长 15 秒一轮)、回到前台 10 秒、走着中继 2 分钟(别常驻)。 */
export const BROWSE_EVERY: Record<BrowseReason, number> = { lost: 15_000, resume: 10_000, relay: 120_000 };

/** 这次要不要浏览(`last` = 上次开始浏览的时刻,没浏览过是 0)。 */
export function shouldBrowse(now: number, last: number, reason: BrowseReason): boolean {
  return now - last >= BROWSE_EVERY[reason];
}
