// 请求处理。所有外部依赖(时间、fetch、限流计数、JWT 缓存)从 deps 进来,测试里换成假的。
//
// POST /v1/register  手机直连:{ v: 1, token, env, host, lang } → { ticket, exp }
// POST /v1/push      电脑:{ v: 1, ticket, ts, collapse?, e } + X-Gtree-Sig → { ok: true }
// GET  /v1/health    → { ok: true, v: 1 }(第 0 步 / 自建时确认部署上了)
//
// 错误只回一个短代码(`{ err: "bad_request" }` 这种),不带内部细节;日志里不打令牌、票、密文、IP。

import { buildApnsRequest, providerTokenBad, sendToApns, tokenGone, type FetchFn } from "./apns.ts";
import { b64uDecode, b64uEncode, utf8d } from "./b64.ts";
import { JwtCache, type ApnsKey } from "./jwt.ts";
import { LIMITS, MemoryLimiter, type RateLimitBinding } from "./ratelimit.ts";
import { verifyPushSig } from "./sig.ts";
import { isLang } from "./texts.ts";
import { MAX_TICKET_CHARS, TICKET_TTL, openTicket, parseTicketKeys, sealTicket, validToken, type ApnsEnv, type TicketKeys } from "./ticket.ts";

export interface Env {
  /** secret:"1:<base64url 32 字节>,2:<…>" */
  TICKET_KEYS?: string;
  /** var:新票用哪个 kid */
  TICKET_KID?: string;
  /** var:Apple 开发者团队 id */
  APNS_TEAM_ID?: string;
  /** var:App 的 bundle id(apns-topic) */
  APNS_TOPIC?: string;
  /** secret:production 用的钥匙 id + .p8 内容 */
  APNS_KEY_ID?: string;
  APNS_KEY_P8?: string;
  /** secret(可选):sandbox(development)单独一把;不配就用上面那把(不限环境的钥匙两边都能用) */
  APNS_SANDBOX_KEY_ID?: string;
  APNS_SANDBOX_KEY_P8?: string;
  /** 可选的 Rate Limiting 绑定 */
  RL_REGISTER?: RateLimitBinding;
  RL_PUSH?: RateLimitBinding;
}

export interface Deps {
  /** unix 秒 */
  now(): number;
  fetch: FetchFn;
  limiter: MemoryLimiter;
  jwt: JwtCache;
}

export const MAX_REGISTER_BODY = 2048;
export const MAX_PUSH_BODY = 8192;
/** 密文解码后最长 2KB(APNs 单条载荷 4KB,base64 后 ~2.7KB + aps 几百字节) */
export const MAX_E_BYTES = 2048;
/** nonce 12 + Poly1305 标签 16 */
export const MIN_E_BYTES = 28;
/** 电脑的时间戳和现在差多少秒以内 */
export const MAX_SKEW = 300;

const HEADERS = { "content-type": "application/json; charset=utf-8", "cache-control": "no-store", "x-content-type-options": "nosniff" };

function json(status: number, v: unknown): Response {
  return new Response(JSON.stringify(v), { status, headers: HEADERS });
}

const fail = (status: number, err: string) => json(status, { err });

/** 读请求体,超过 max 字节返回 null(不信 Content-Length,边读边数)。 */
async function readCapped(req: Request, max: number): Promise<Uint8Array | null> {
  const cl = req.headers.get("content-length");
  if (cl !== null && !(Number(cl) <= max)) return null;
  if (!req.body) return new Uint8Array();
  const reader = req.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > max) {
      await reader.cancel().catch(() => {});
      return null;
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let o = 0;
  for (const c of chunks) {
    out.set(c, o);
    o += c.length;
  }
  return out;
}

function parseJson(b: Uint8Array): Record<string, unknown> | null {
  try {
    const v = JSON.parse(utf8d.decode(b));
    return v && typeof v === "object" && !Array.isArray(v) ? v : null;
  } catch {
    return null;
  }
}

function isJson(req: Request): boolean {
  return (req.headers.get("content-type") ?? "").toLowerCase().startsWith("application/json");
}

function apnsKey(env: Env, which: ApnsEnv): ApnsKey | null {
  const team = env.APNS_TEAM_ID;
  if (!team) return null;
  if (which === "development" && env.APNS_SANDBOX_KEY_ID && env.APNS_SANDBOX_KEY_P8) {
    return { keyId: env.APNS_SANDBOX_KEY_ID, teamId: team, p8: env.APNS_SANDBOX_KEY_P8 };
  }
  if (env.APNS_KEY_ID && env.APNS_KEY_P8) return { keyId: env.APNS_KEY_ID, teamId: team, p8: env.APNS_KEY_P8 };
  return null;
}

export function createHandler(deps: Deps) {
  // 票密钥按配置串缓存(importKey 不必每个请求做一次)
  let keyCache: { spec: string; kid: string; keys: Promise<TicketKeys | null> } | null = null;
  const ticketKeys = (env: Env): Promise<TicketKeys | null> => {
    const spec = env.TICKET_KEYS ?? "";
    const kid = env.TICKET_KID ?? "";
    if (!keyCache || keyCache.spec !== spec || keyCache.kid !== kid) {
      keyCache = { spec, kid, keys: parseTicketKeys(spec, kid).catch(() => null) };
    }
    return keyCache.keys;
  };

  async function register(req: Request, env: Env, ip: string): Promise<Response> {
    const now = deps.now();
    if (!deps.limiter.take(now, [{ key: `r:${ip}`, limit: LIMITS.registerPerIpHour, window: 3600 }])) return fail(429, "rate_limited");
    if (env.RL_REGISTER && !(await env.RL_REGISTER.limit({ key: ip })).success) return fail(429, "rate_limited");
    if (!isJson(req)) return fail(415, "bad_request");
    const raw = await readCapped(req, MAX_REGISTER_BODY);
    if (!raw) return fail(413, "too_large");
    const v = parseJson(raw);
    if (!v || v.v !== 1) return fail(400, "bad_request");
    const token = typeof v.token === "string" ? v.token.toLowerCase() : "";
    if (!validToken(token)) return fail(400, "bad_token");
    if (v.env !== "production" && v.env !== "development") return fail(400, "bad_env");
    if (typeof v.host !== "string" || v.host.length !== 43 || b64uDecode(v.host)?.length !== 32) return fail(400, "bad_host");
    if (!isLang(v.lang)) return fail(400, "bad_lang");
    const keys = await ticketKeys(env);
    if (!keys) return fail(500, "misconfigured");
    // 这个环境没有能用的 APNs 钥匙:票发了也推不出去,注册时就说
    if (!apnsKey(env, v.env)) return fail(400, "bad_env");
    const tid = b64uEncode(crypto.getRandomValues(new Uint8Array(8)));
    const exp = now + TICKET_TTL;
    const ticket = await sealTicket(keys, { token, env: v.env, host: v.host, lang: v.lang, iat: now, exp, tid });
    return json(200, { ticket, exp });
  }

  async function push(req: Request, env: Env, ip: string): Promise<Response> {
    const now = deps.now();
    const badKey = `b:${ip}`;
    // 刷坏请求的来源:先挡掉,不再花 CPU 解票验签
    if (!deps.limiter.ok(now, badKey, LIMITS.badPushPerIpHour)) return fail(429, "rate_limited");
    const bad = (status: number, err: string) => {
      deps.limiter.add(now, badKey, 3600);
      return fail(status, err);
    };
    if (!isJson(req)) return bad(415, "bad_request");
    const sig = req.headers.get("x-gtree-sig") ?? "";
    if (sig.length !== 86) return bad(401, "bad_sig");
    const raw = await readCapped(req, MAX_PUSH_BODY);
    if (!raw) return bad(413, "too_large");
    const v = parseJson(raw);
    if (!v || v.v !== 1) return bad(400, "bad_request");
    const { ticket, ts, collapse, e } = v;
    if (typeof ticket !== "string" || ticket.length > MAX_TICKET_CHARS) return bad(400, "bad_request");
    if (!Number.isSafeInteger(ts)) return bad(400, "bad_request");
    if (collapse !== undefined && (typeof collapse !== "string" || !/^[A-Za-z0-9_-]{1,64}$/.test(collapse))) return bad(400, "bad_request");
    const eb = typeof e === "string" ? b64uDecode(e) : null;
    if (!eb || eb.length < MIN_E_BYTES || eb.length > MAX_E_BYTES) return bad(400, "bad_request");
    const keys = await ticketKeys(env);
    if (!keys) return fail(500, "misconfigured");
    const t = await openTicket(keys, ticket);
    if (!t) return bad(401, "bad_ticket");
    // 先验签再说票过没过期:没有电脑私钥的人拿到的一律是 401,看不出票的任何状态
    if (!(await verifyPushSig(t.host, raw, sig))) return bad(401, "bad_sig");
    if (t.exp <= now) return fail(410, "expired");
    if (Math.abs((ts as number) - now) > MAX_SKEW) return fail(401, "stale");
    const okRate = deps.limiter.take(now, [
      { key: `h:${t.tid}`, limit: LIMITS.pushPerTicketHour, window: 3600 },
      { key: `d:${t.tid}`, limit: LIMITS.pushPerTicketDay, window: 86400 },
    ]);
    if (!okRate) return fail(429, "rate_limited");
    if (env.RL_PUSH && !(await env.RL_PUSH.limit({ key: t.tid })).success) return fail(429, "rate_limited");
    const key = apnsKey(env, t.env);
    if (!key || !env.APNS_TOPIC) return fail(500, "misconfigured");
    let jwt: string;
    try {
      jwt = await deps.jwt.get(key, now);
    } catch {
      return fail(500, "misconfigured");
    }
    const r = await sendToApns(buildApnsRequest({ token: t.token, env: t.env, lang: t.lang, collapse: collapse as string | undefined, e: e as string, now }, jwt, env.APNS_TOPIC), deps.fetch);
    if (r.status === 200) return json(200, { ok: true });
    if (tokenGone(r)) return fail(410, "gone");
    if (providerTokenBad(r)) deps.jwt.invalidate(key);
    // 只记状态和 Apple 给的原因(BadTopic 这种),不记令牌 / 内容
    console.log(`apns ${r.status} ${r.reason ?? ""}`);
    return json(502, { err: "apns", status: r.status });
  }

  return async function handle(req: Request, env: Env): Promise<Response> {
    const url = new URL(req.url);
    const ip = req.headers.get("cf-connecting-ip") ?? "unknown";
    try {
      if (url.pathname === "/v1/register") return req.method === "POST" ? await register(req, env, ip) : fail(405, "method");
      if (url.pathname === "/v1/push") return req.method === "POST" ? await push(req, env, ip) : fail(405, "method");
      if (url.pathname === "/v1/health" && req.method === "GET") return json(200, { ok: true, v: 1 });
      return fail(404, "not_found");
    } catch {
      return fail(500, "internal");
    }
  };
}
