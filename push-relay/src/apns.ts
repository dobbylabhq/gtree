// 发 APNs 这一步单独放在这里:Workers 的 fetch 到 APNs 是不是 HTTP/2 还没实测(APNs 只收 HTTP/2,
// 见 docs/mobile-push-plan.md 第九节、README「第 0 步」)。不通的话只换 `sendToApns` 的实现(比如改用 TCP connect()
// 自己说 HTTP/2),请求长什么样(`buildApnsRequest`)和其余逻辑都不动。

import { ALERT, type Lang } from "./texts.ts";
import type { ApnsEnv } from "./ticket.ts";

export const APNS_HOSTS: Record<ApnsEnv, string> = {
  production: "https://api.push.apple.com",
  development: "https://api.sandbox.push.apple.com",
};

/** 「在等你」过了一小时再送到没意义 */
export const APNS_EXPIRATION = 3600;

export interface ApnsMessage {
  token: string;
  env: ApnsEnv;
  lang: Lang;
  /** 同一张卡的推送在手机上合成一条(≤ 64 字节) */
  collapse?: string;
  /** 电脑用推送密钥加密的内容(base64url),原样转发 */
  e: string;
  now: number;
}

export interface ApnsRequest {
  url: string;
  headers: Record<string, string>;
  body: string;
}

export function buildApnsRequest(m: ApnsMessage, jwt: string, topic: string): ApnsRequest {
  const alert = ALERT[m.lang];
  const headers: Record<string, string> = {
    authorization: `bearer ${jwt}`,
    "apns-topic": topic,
    "apns-push-type": "alert",
    "apns-priority": "10",
    "apns-expiration": String(m.now + APNS_EXPIRATION),
    "content-type": "application/json",
  };
  if (m.collapse) headers["apns-collapse-id"] = m.collapse;
  const body = JSON.stringify({
    aps: { alert: { title: alert.title, body: alert.body }, sound: "default", "mutable-content": 1, "thread-id": "gtree" },
    g: { v: 1, e: m.e },
  });
  return { url: `${APNS_HOSTS[m.env]}/3/device/${m.token}`, headers, body };
}

export interface ApnsResult {
  /** HTTP 状态;0 = 没连上 / 抛错 */
  status: number;
  /** APNs 回的 `reason`(出错时),比如 BadDeviceToken */
  reason?: string;
}

export type FetchFn = (url: string, init: RequestInit) => Promise<Response>;

/** 真正往 APNs 发。只往 APNS_HOSTS 里的两个固定地址发(地址由 buildApnsRequest 拼,令牌已校验过只有 hex)。 */
export async function sendToApns(req: ApnsRequest, fetchFn: FetchFn): Promise<ApnsResult> {
  if (!Object.values(APNS_HOSTS).some((h) => req.url.startsWith(h + "/3/device/"))) return { status: 0, reason: "bad_url" };
  let res: Response;
  try {
    res = await fetchFn(req.url, { method: "POST", headers: req.headers, body: req.body, redirect: "manual" });
  } catch {
    return { status: 0 };
  }
  if (res.status === 200) {
    await res.body?.cancel().catch(() => {});
    return { status: 200 };
  }
  let reason: string | undefined;
  try {
    const text = (await res.text()).slice(0, 512);
    const r = JSON.parse(text)?.reason;
    if (typeof r === "string" && /^[A-Za-z]{1,64}$/.test(r)) reason = r;
  } catch {
    // 没有 / 不是 JSON:只看状态码
  }
  return { status: res.status, reason };
}

/** 设备令牌作废了:电脑该把这张票删掉(410 Unregistered、400 BadDeviceToken / DeviceTokenNotForTopic)。 */
export function tokenGone(r: ApnsResult): boolean {
  return r.status === 410 || (r.status === 400 && (r.reason === "BadDeviceToken" || r.reason === "DeviceTokenNotForTopic"));
}

/** 我们的 JWT 不对 / 过期了:清缓存 */
export function providerTokenBad(r: ApnsResult): boolean {
  return r.status === 403 && (r.reason === "ExpiredProviderToken" || r.reason === "InvalidProviderToken");
}
