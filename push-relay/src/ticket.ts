// 票:设备令牌 + 电脑公钥 + 语言封在一起,用转发服务自己的密钥加密。转发服务不存任何东西,票交给电脑保管,
// 推送时原样带回来。电脑解不开(拿不到设备令牌),光有票也推不了(要电脑私钥签名,见 sig.ts)。
//
// 格式(base64url):v(1) = 1 ‖ kid(1) ‖ nonce(12) ‖ AES-256-GCM(TICKET_KEYS[kid], JSON, aad = "gtree-push-ticket v1")
// JSON:{ t: 设备令牌 hex 小写, e: "p" | "d"(production / development), h: 电脑 Ed25519 公钥 base64url,
//        l: 语言, iat, exp: unix 秒, tid: 8 字节随机 base64url(只用来限流) }

import { b64uDecode, b64uEncode, buf, utf8, utf8d } from "./b64.ts";
import { isLang, type Lang } from "./texts.ts";

export const TICKET_VERSION = 1;
export const TICKET_AAD = utf8.encode("gtree-push-ticket v1");
/** 票的有效期(秒):30 天。手机连上电脑时剩不到 7 天就重新注册一张 */
export const TICKET_TTL = 30 * 24 * 3600;
/** 票的 base64url 最长多少字符(令牌最长 200 hex、其余字段固定,实际 ~400) */
export const MAX_TICKET_CHARS = 1024;

export type ApnsEnv = "production" | "development";

export interface TicketBody {
  token: string;
  env: ApnsEnv;
  host: string;
  lang: Lang;
  iat: number;
  exp: number;
  tid: string;
}

export interface TicketKeys {
  /** 新票用哪把 */
  current: number;
  keys: Map<number, CryptoKey>;
}

/** `TICKET_KEYS` = "1:<base64url 32 字节>,2:<…>";`TICKET_KID` = 新票用的那个 kid。旧 kid 留着就能继续解旧票(轮换用)。 */
export async function parseTicketKeys(spec: string | undefined, kid: string | undefined): Promise<TicketKeys | null> {
  if (!spec) return null;
  const keys = new Map<number, CryptoKey>();
  for (const part of spec.split(",")) {
    const m = /^\s*(\d{1,3}):([A-Za-z0-9_-]+)\s*$/.exec(part);
    if (!m) return null;
    const id = Number(m[1]);
    const raw = b64uDecode(m[2]);
    if (id < 0 || id > 255 || !raw || raw.length !== 32) return null;
    keys.set(id, await crypto.subtle.importKey("raw", buf(raw), { name: "AES-GCM" }, false, ["encrypt", "decrypt"]));
  }
  const current = Number(kid ?? "");
  if (!Number.isInteger(current) || !keys.has(current)) return null;
  return { current, keys };
}

export async function sealTicket(k: TicketKeys, body: TicketBody, nonce?: Uint8Array): Promise<string> {
  const n = nonce ?? crypto.getRandomValues(new Uint8Array(12));
  const plain = utf8.encode(
    JSON.stringify({ t: body.token, e: body.env === "production" ? "p" : "d", h: body.host, l: body.lang, iat: body.iat, exp: body.exp, tid: body.tid }),
  );
  const key = k.keys.get(k.current)!;
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv: buf(n), additionalData: buf(TICKET_AAD) }, key, buf(plain)));
  const out = new Uint8Array(2 + 12 + ct.length);
  out[0] = TICKET_VERSION;
  out[1] = k.current;
  out.set(n, 2);
  out.set(ct, 14);
  return b64uEncode(out);
}

/** 解票。任何不对(格式、kid 不认识、被改过、内容不合规)都返回 null —— 不区分原因,免得给猜票的人提示。 */
export async function openTicket(k: TicketKeys, ticket: string): Promise<TicketBody | null> {
  if (typeof ticket !== "string" || ticket.length > MAX_TICKET_CHARS) return null;
  const raw = b64uDecode(ticket);
  if (!raw || raw.length < 2 + 12 + 16 || raw[0] !== TICKET_VERSION) return null;
  const key = k.keys.get(raw[1]);
  if (!key) return null;
  let plain: Uint8Array;
  try {
    plain = new Uint8Array(
      await crypto.subtle.decrypt({ name: "AES-GCM", iv: buf(raw.subarray(2, 14)), additionalData: buf(TICKET_AAD) }, key, buf(raw.subarray(14))),
    );
  } catch {
    return null;
  }
  let v: Record<string, unknown>;
  try {
    v = JSON.parse(utf8d.decode(plain));
  } catch {
    return null;
  }
  // 票是自己发的,内容理应合规;还是按注册时的规则再查一遍(密钥泄露 / 代码改错时不至于把怪东西拼进 APNs 的地址)
  const token = v.t, host = v.h, lang = v.l, tid = v.tid;
  if (typeof token !== "string" || !validToken(token)) return null;
  if (v.e !== "p" && v.e !== "d") return null;
  if (typeof host !== "string" || b64uDecode(host)?.length !== 32) return null;
  if (!isLang(lang)) return null;
  if (!Number.isSafeInteger(v.iat) || !Number.isSafeInteger(v.exp)) return null;
  if (typeof tid !== "string" || b64uDecode(tid)?.length !== 8) return null;
  return { token, env: v.e === "p" ? "production" : "development", host, lang, iat: v.iat as number, exp: v.exp as number, tid };
}

/** APNs 设备令牌:十六进制小写,偶数位。现在是 32 字节(64 位),Apple 说过长度可能变,放宽到 16–100 字节。 */
export function validToken(t: string): boolean {
  return /^[0-9a-f]+$/.test(t) && t.length % 2 === 0 && t.length >= 32 && t.length <= 200;
}
