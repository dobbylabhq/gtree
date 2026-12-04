// 转发服务的离线测试:node --test test/(Node ≥ 22.18 直接跑 .ts)。不连网、不连 APNs —— fetch 换成假的,逐项断言请求。

import assert from "node:assert/strict";
import { createDecipheriv } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { APNS_EXPIRATION, buildApnsRequest, sendToApns, type FetchFn } from "../src/apns.ts";
import { b64uDecode, b64uEncode, buf, hexToBytes, utf8 } from "../src/b64.ts";
import { createHandler, type Env } from "../src/handler.ts";
import { JWT_PERIOD, JwtCache, makeJwt, importP8 } from "../src/jwt.ts";
import { LIMITS, MemoryLimiter } from "../src/ratelimit.ts";
import { signedMessage, verifyPushSig } from "../src/sig.ts";
import { ALERT } from "../src/texts.ts";
import { TICKET_TTL, openTicket, parseTicketKeys, sealTicket } from "../src/ticket.ts";

const V = JSON.parse(readFileSync(new URL("./vectors.json", import.meta.url), "utf8"));
const NOW = 1764830000;
const TOKEN = "ab".repeat(32);

// ── 测试用的钥匙 ──────────────────────────────────────────────────────────

async function apnsTestKey() {
  const kp = (await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const der = new Uint8Array(await crypto.subtle.exportKey("pkcs8", kp.privateKey));
  const pem = `-----BEGIN PRIVATE KEY-----\n${Buffer.from(der).toString("base64").replace(/(.{64})/g, "$1\n")}\n-----END PRIVATE KEY-----\n`;
  return { pem, pub: kp.publicKey };
}

async function hostTestKey() {
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const pub = b64uEncode(new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey)));
  const signBody = async (body: string) =>
    b64uEncode(new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, kp.privateKey, buf(signedMessage(utf8.encode(body))))));
  return { pub, signBody };
}

async function verifyJwt(jwt: string, pub: CryptoKey) {
  const [h, c, s] = jwt.split(".");
  const ok = await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, buf(b64uDecode(s)!), buf(utf8.encode(`${h}.${c}`)));
  return { ok, header: JSON.parse(Buffer.from(b64uDecode(h)!).toString()), claims: JSON.parse(Buffer.from(b64uDecode(c)!).toString()) };
}

// ── 一套可控的环境 ────────────────────────────────────────────────────────

interface Call {
  url: string;
  init: RequestInit;
}

async function setup(opts: { apns?: (c: Call) => Response | Promise<Response> } = {}) {
  const apns = await apnsTestKey();
  const env: Env = {
    TICKET_KEYS: `1:${b64uEncode(new Uint8Array(32).fill(1))},2:${b64uEncode(new Uint8Array(32).fill(2))}`,
    TICKET_KID: "2",
    APNS_TEAM_ID: "TEAM123456",
    APNS_TOPIC: "com.example.gtree",
    APNS_KEY_ID: "KEYID12345",
    APNS_KEY_P8: apns.pem,
  };
  const calls: Call[] = [];
  const clock = { now: NOW };
  const fetchFn: FetchFn = async (url, init) => {
    const c = { url, init };
    calls.push(c);
    return opts.apns ? opts.apns(c) : new Response(null, { status: 200, headers: { "apns-id": "x" } });
  };
  const jwt = new JwtCache();
  const limiter = new MemoryLimiter();
  const handle = createHandler({ now: () => clock.now, fetch: fetchFn, limiter, jwt });
  const host = await hostTestKey();
  const call = (path: string, init: RequestInit & { ip?: string } = {}) => {
    const headers = new Headers(init.headers);
    headers.set("cf-connecting-ip", init.ip ?? "203.0.113.9");
    return handle(new Request(`https://push.example.com${path}`, { ...init, headers }), env);
  };
  const register = (body: unknown, ip?: string) =>
    call("/v1/register", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body), ip });
  const ticketFor = async (over: Record<string, unknown> = {}, ip?: string) => {
    const r = await register({ v: 1, token: TOKEN, env: "production", host: host.pub, lang: "zh", ...over }, ip);
    assert.equal(r.status, 200);
    return (await r.json()) as { ticket: string; exp: number };
  };
  const pushRaw = (body: string, sig: string, ip?: string) =>
    call("/v1/push", { method: "POST", headers: { "content-type": "application/json", "x-gtree-sig": sig }, body, ip });
  const push = async (ticket: string, over: Record<string, unknown> = {}, ip?: string) => {
    const body = JSON.stringify({ v: 1, ticket, ts: clock.now, collapse: "card-1", e: V.e, ...over });
    return pushRaw(body, await host.signBody(body), ip);
  };
  return { env, calls, clock, handle, call, register, ticketFor, push, pushRaw, host, apns, limiter, jwt };
}

// ── base64url ─────────────────────────────────────────────────────────────

test("base64url:往返、拒非法字符和非规范写法", () => {
  for (let n = 0; n < 40; n++) {
    const b = Uint8Array.from({ length: n }, (_, i) => (i * 37 + n) & 0xff);
    assert.deepEqual(b64uDecode(b64uEncode(b)), b);
  }
  assert.equal(b64uDecode("ab+c"), null);
  assert.equal(b64uDecode("abc="), null);
  assert.equal(b64uDecode("a"), null);
  // "AB" 和 "AC" 解出来都是 0x00 —— 只认末尾位为 0 的那种写法
  assert.deepEqual(b64uDecode("AA"), new Uint8Array([0]));
  assert.equal(b64uDecode("AB"), null);
  assert.deepEqual(hexToBytes("0aFF"), new Uint8Array([10, 255]));
  assert.equal(hexToBytes("0g"), null);
});

// ── 票 ────────────────────────────────────────────────────────────────────

test("票:和向量一致、能解开、改一位 / 换 kid / 换 aad 都解不开", async () => {
  const keys = (await parseTicketKeys(V.ticket_keys, V.ticket_kid))!;
  assert.equal(await sealTicket(keys, V.ticket_body, hexToBytes(V.ticket_nonce_hex)!), V.ticket);
  assert.deepEqual(await openTicket(keys, V.ticket), V.ticket_body);
  const raw = b64uDecode(V.ticket)!;
  for (const i of [0, 1, 5, 20, raw.length - 1]) {
    const bad = raw.slice();
    bad[i] ^= 1;
    assert.equal(await openTicket(keys, b64uEncode(bad)), null, `改第 ${i} 字节`);
  }
  // 别的密钥
  const other = (await parseTicketKeys(`7:${b64uEncode(new Uint8Array(32).fill(9))}`, "7"))!;
  assert.equal(await openTicket(other, V.ticket), null);
  assert.equal(await openTicket(keys, "!!"), null);
  assert.equal(await openTicket(keys, "A".repeat(2000)), null);
});

test("票:轮换 —— 新票用新 kid,旧 kid 留着的话旧票还能解", async () => {
  const a = `1:${b64uEncode(new Uint8Array(32).fill(1))}`;
  const b = `2:${b64uEncode(new Uint8Array(32).fill(2))}`;
  const old = (await parseTicketKeys(a, "1"))!;
  const body = { ...V.ticket_body };
  const t1 = await sealTicket(old, body);
  const both = (await parseTicketKeys(`${a},${b}`, "2"))!;
  const t2 = await sealTicket(both, body);
  assert.equal(b64uDecode(t2)![1], 2);
  assert.deepEqual(await openTicket(both, t1), body);
  assert.deepEqual(await openTicket(both, t2), body);
  // 旧 kid 删掉以后旧票作废
  assert.equal(await openTicket((await parseTicketKeys(b, "2"))!, t1), null);
  // 配置写错:返回 null(处理请求时回 500)
  assert.equal(await parseTicketKeys(a, "2"), null);
  assert.equal(await parseTicketKeys("1:short", "1"), null);
  assert.equal(await parseTicketKeys(undefined, "1"), null);
});

// ── 签名 ──────────────────────────────────────────────────────────────────

test("签名:向量(Rust / node 签的)WebCrypto 验得过;改请求体、换公钥都不过", async () => {
  const body = utf8.encode(V.body);
  assert.equal(await verifyPushSig(V.host_pub_b64, body, V.sig_b64), true);
  const bad = body.slice();
  bad[10] ^= 1;
  assert.equal(await verifyPushSig(V.host_pub_b64, bad, V.sig_b64), false);
  const other = await hostTestKey();
  assert.equal(await verifyPushSig(other.pub, body, V.sig_b64), false);
  assert.equal(await verifyPushSig(V.host_pub_b64, body, "short"), false);
  // 没有前缀的签名(别的用途签的)不认
  assert.equal(await verifyPushSig(other.pub, body, await other.signBody("")), false);
});

test("推送内容:向量的密文用推送密钥能解开(App 侧照这个解)", () => {
  const e = Buffer.from(b64uDecode(V.e)!);
  const d = createDecipheriv("chacha20-poly1305", Buffer.from(b64uDecode(V.push_key_b64)!), e.subarray(0, 12), { authTagLength: 16 });
  d.setAAD(utf8.encode("gtree-push-e v1"), { plaintextLength: e.length - 28 });
  d.setAuthTag(e.subarray(e.length - 16));
  const plain = Buffer.concat([d.update(e.subarray(12, e.length - 16)), d.final()]).toString("utf8");
  assert.equal(plain, V.plain);
  assert.deepEqual(Buffer.from(hexToBytes(V.e_nonce_hex)!), e.subarray(0, 12));
});

test("向量整条走一遍:票 + 签名 + 请求体进转发服务,发出 APNs 请求", async () => {
  const calls: Call[] = [];
  const apns = await apnsTestKey();
  const handle = createHandler({
    now: () => V.ts,
    fetch: async (url, init) => (calls.push({ url, init }), new Response(null, { status: 200 })),
    limiter: new MemoryLimiter(),
    jwt: new JwtCache(),
  });
  const env: Env = { TICKET_KEYS: V.ticket_keys, TICKET_KID: V.ticket_kid, APNS_TEAM_ID: "T", APNS_TOPIC: "com.example.gtree", APNS_KEY_ID: "K", APNS_KEY_P8: apns.pem };
  const r = await handle(
    new Request("https://x/v1/push", { method: "POST", headers: { "content-type": "application/json", "x-gtree-sig": V.sig_b64 }, body: V.body }),
    env,
  );
  assert.equal(r.status, 200, await r.clone().text());
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, `https://api.sandbox.push.apple.com/3/device/${V.ticket_body.token}`);
});

// ── JWT ───────────────────────────────────────────────────────────────────

test("JWT:ES256、kid / iss 对、iat 按 30 分钟取整、同一时段复用、过了换新、清缓存重算", async () => {
  const { pem, pub } = await apnsTestKey();
  const k = { keyId: "ABC123DEFG", teamId: "5379S95LF7", p8: pem };
  const cache = new JwtCache();
  const a = await cache.get(k, NOW + 10);
  const v = await verifyJwt(a, pub);
  assert.equal(v.ok, true);
  assert.deepEqual(v.header, { alg: "ES256", kid: "ABC123DEFG" });
  assert.equal(v.claims.iss, "5379S95LF7");
  assert.equal(v.claims.iat, Math.floor((NOW + 10) / JWT_PERIOD) * JWT_PERIOD);
  assert.equal(b64uDecode(a.split(".")[2])!.length, 64, "签名是 r‖s 64 字节");
  assert.equal(await cache.get(k, NOW + 20), a, "同一时段复用");
  const later = await cache.get(k, v.claims.iat + JWT_PERIOD);
  assert.notEqual(later, a);
  assert.equal((await verifyJwt(later, pub)).claims.iat, v.claims.iat + JWT_PERIOD);
  cache.invalidate(k);
  assert.notEqual(await cache.get(k, v.claims.iat + JWT_PERIOD), later, "清缓存后重签(ECDSA 每次签名不同)");
  // 不同的 iat 直接 makeJwt
  const key = await importP8(pem);
  assert.equal((await verifyJwt(await makeJwt(key, "K", "T", 1), pub)).ok, true);
  await assert.rejects(importP8("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"));
});

// ── APNs 请求格式 ─────────────────────────────────────────────────────────

test("APNs 请求:地址、头、体逐项;锁屏文字从固定表取", async () => {
  for (const [env, host] of [["production", "api.push.apple.com"], ["development", "api.sandbox.push.apple.com"]] as const) {
    for (const lang of ["zh", "en", "ja"] as const) {
      const req = buildApnsRequest({ token: TOKEN, env, lang, collapse: "c1", e: "ZZZ", now: NOW }, "JWT", "com.example.gtree");
      assert.equal(req.url, `https://${host}/3/device/${TOKEN}`);
      assert.deepEqual(req.headers, {
        authorization: "bearer JWT",
        "apns-topic": "com.example.gtree",
        "apns-push-type": "alert",
        "apns-priority": "10",
        "apns-expiration": String(NOW + APNS_EXPIRATION),
        "apns-collapse-id": "c1",
        "content-type": "application/json",
      });
      assert.deepEqual(JSON.parse(req.body), {
        aps: { alert: { title: "gtree", body: ALERT[lang].body }, sound: "default", "mutable-content": 1, "thread-id": "gtree" },
        g: { v: 1, e: "ZZZ" },
      });
    }
  }
  assert.ok(!("apns-collapse-id" in buildApnsRequest({ token: TOKEN, env: "production", lang: "en", e: "x", now: NOW }, "J", "t").headers));
  // 只往 Apple 的两个地址发
  let hit = 0;
  const r = await sendToApns({ url: "https://evil.example/3/device/x", headers: {}, body: "" }, async () => (hit++, new Response()));
  assert.equal(r.status, 0);
  assert.equal(hit, 0);
});

test("推送:成功时 APNs 收到的就是该收的(假 fetch 逐项断言),JWT 用 Worker 的钥匙验得过", async () => {
  const s = await setup();
  const { ticket, exp } = await s.ticketFor({ lang: "ja" });
  assert.equal(exp, NOW + TICKET_TTL);
  const r = await s.push(ticket);
  assert.equal(r.status, 200);
  assert.deepEqual(await r.json(), { ok: true });
  assert.equal(r.headers.get("cache-control"), "no-store");
  assert.equal(s.calls.length, 1);
  const c = s.calls[0];
  assert.equal(c.url, `https://api.push.apple.com/3/device/${TOKEN}`);
  assert.equal(c.init.method, "POST");
  assert.equal(c.init.redirect, "manual");
  const h = c.init.headers as Record<string, string>;
  assert.equal(h["apns-topic"], "com.example.gtree");
  assert.equal(h["apns-collapse-id"], "card-1");
  assert.equal(h["apns-expiration"], String(NOW + 3600));
  const jwt = await verifyJwt(h.authorization.replace(/^bearer /, ""), s.apns.pub);
  assert.equal(jwt.ok, true);
  assert.equal(jwt.header.kid, "KEYID12345");
  const body = JSON.parse(c.init.body as string);
  assert.equal(body.aps.alert.body, ALERT.ja.body);
  assert.equal(body.g.e, V.e, "密文原样转发");
  // 令牌大写注册也行(统一成小写)
  const t2 = await s.ticketFor({ token: TOKEN.toUpperCase(), env: "development" });
  assert.equal((await s.push(t2.ticket)).status, 200);
  assert.equal(s.calls[1].url, `https://api.sandbox.push.apple.com/3/device/${TOKEN}`);
});

// ── 注册的校验 ────────────────────────────────────────────────────────────

test("注册:字段校验", async () => {
  const s = await setup();
  const ok = { v: 1, token: TOKEN, env: "production", host: s.host.pub, lang: "zh" };
  const bad: [Record<string, unknown>, string][] = [
    [{ ...ok, v: 2 }, "bad_request"],
    [{ ...ok, token: "xyz" }, "bad_token"],
    [{ ...ok, token: "ab".repeat(8) }, "bad_token"],
    [{ ...ok, token: "a".repeat(63) }, "bad_token"],
    [{ ...ok, token: "ab".repeat(101) }, "bad_token"],
    [{ ...ok, token: "ab/../".repeat(11) }, "bad_token"],
    [{ ...ok, env: "staging" }, "bad_env"],
    [{ ...ok, host: "abc" }, "bad_host"],
    [{ ...ok, host: b64uEncode(new Uint8Array(31)) }, "bad_host"],
    [{ ...ok, lang: "fr" }, "bad_lang"],
  ];
  for (const [i, [b, err]] of bad.entries()) {
    const r = await s.register(b, `198.51.100.${i}`);
    assert.equal(r.status, 400, JSON.stringify(b));
    assert.deepEqual(await r.json(), { err });
  }
  // 不是 JSON 的 content-type(浏览器的简单请求)不收
  const r = await s.call("/v1/register", { method: "POST", headers: { "content-type": "text/plain" }, body: JSON.stringify(ok), ip: "192.0.2.50" });
  assert.equal(r.status, 415);
  // 太大
  const big = await s.call("/v1/register", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ ...ok, pad: "x".repeat(5000) }), ip: "192.0.2.51" });
  assert.equal(big.status, 413);
  // GET / 别的路径
  assert.equal((await s.call("/v1/register")).status, 405);
  assert.equal((await s.call("/v1/nope", { method: "POST" })).status, 404);
  assert.deepEqual(await (await s.call("/v1/health")).json(), { ok: true, v: 1 });
  // sandbox 没单独配钥匙时用主钥匙;主钥匙也没有就不发票
  const noKey = { ...s.env, APNS_KEY_P8: undefined };
  const h = createHandler({ now: () => NOW, fetch: async () => new Response(), limiter: new MemoryLimiter(), jwt: new JwtCache() });
  const r2 = await h(new Request("https://x/v1/register", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(ok) }), noKey);
  assert.equal(r2.status, 400);
  // 票密钥没配:500,不说细节
  const r3 = await h(new Request("https://x/v1/register", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(ok) }), { ...s.env, TICKET_KEYS: undefined });
  assert.deepEqual([r3.status, await r3.json()], [500, { err: "misconfigured" }]);
});

test("注册:每个 IP 每小时 10 次,过了一小时恢复;别的 IP 不受影响", async () => {
  const s = await setup();
  for (let i = 0; i < LIMITS.registerPerIpHour; i++) await s.ticketFor({}, "203.0.113.1");
  const r = await s.register({ v: 1, token: TOKEN, env: "production", host: s.host.pub, lang: "zh" }, "203.0.113.1");
  assert.equal(r.status, 429);
  await s.ticketFor({}, "203.0.113.2");
  s.clock.now += 3601;
  await s.ticketFor({}, "203.0.113.1");
});

test("注册:每张票的 tid 不同、票之间不能互换", async () => {
  const s = await setup();
  const keys = (await parseTicketKeys(s.env.TICKET_KEYS, s.env.TICKET_KID))!;
  const a = await openTicket(keys, (await s.ticketFor()).ticket);
  const b = await openTicket(keys, (await s.ticketFor()).ticket);
  assert.ok(a && b && a.tid !== b.tid);
});

// ── 推送的拒绝路径 ────────────────────────────────────────────────────────

test("推送:签名不对 / 别的电脑签的 / 改了请求体 / 坏票 —— 都 401,不发 APNs", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  const body = JSON.stringify({ v: 1, ticket, ts: NOW, e: V.e });
  const other = await hostTestKey();
  assert.equal((await s.pushRaw(body, await other.signBody(body))).status, 401, "别的电脑的私钥");
  const sig = await s.host.signBody(body);
  assert.equal((await s.pushRaw(body.replace(`"ts":${NOW}`, `"ts":${NOW + 1}`), sig)).status, 401, "签完改了请求体");
  assert.equal((await s.pushRaw(body, "x".repeat(86))).status, 401);
  assert.equal((await s.pushRaw(body, "")).status, 401);
  const bt = JSON.stringify({ v: 1, ticket: ticket.slice(0, -2) + "AA", ts: NOW, e: V.e });
  const r = await s.pushRaw(bt, await s.host.signBody(bt));
  assert.deepEqual([r.status, await r.json()], [401, { err: "bad_ticket" }]);
  // 拿别人的票、用自己的私钥签:票里钉的是别人的公钥,不过
  // (两套环境用同一组票密钥,所以这张票在 s 里解得开)
  const theirs = await setup();
  const t2 = (await theirs.ticketFor()).ticket;
  const r2 = await s.push(t2);
  assert.deepEqual([r2.status, await r2.json()], [401, { err: "bad_sig" }]);
  assert.equal(s.calls.length, 0);
});

test("推送:票过期 410(先验签,没私钥的人看不出票过没过期)", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  s.clock.now += TICKET_TTL;
  const r = await s.push(ticket);
  assert.deepEqual([r.status, await r.json()], [410, { err: "expired" }]);
  const body = JSON.stringify({ v: 1, ticket, ts: s.clock.now, e: V.e });
  const stranger = await hostTestKey();
  const r2 = await s.pushRaw(body, await stranger.signBody(body));
  assert.deepEqual([r2.status, await r2.json()], [401, { err: "bad_sig" }]);
  assert.equal(s.calls.length, 0);
});

test("推送:时间戳差 5 分钟以上 401(重放窗口)", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  assert.equal((await s.push(ticket, { ts: NOW - 301 })).status, 401);
  assert.equal((await s.push(ticket, { ts: NOW + 301 })).status, 401);
  assert.equal((await s.push(ticket, { ts: NOW - 300 })).status, 200);
  assert.equal((await s.push(ticket, { ts: 1.5 })).status, 400);
});

test("推送:格式校验(collapse、密文长度、版本、请求体大小、content-type)", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  const cases: Record<string, unknown>[] = [
    { collapse: "a b" },
    { collapse: "x".repeat(65) },
    { collapse: 5 },
    { e: b64uEncode(new Uint8Array(27)) },
    { e: b64uEncode(new Uint8Array(2049)) },
    { e: "!!" },
    { v: 2 },
    { ticket: 5 },
  ];
  for (const c of cases) {
    const ip = `198.51.100.${cases.indexOf(c)}`;
    assert.equal((await s.push(ticket, c, ip)).status, 400, JSON.stringify(c).slice(0, 80));
  }
  // 不带 collapse 可以
  assert.equal((await s.push(ticket, { collapse: undefined })).status, 200);
  // 2048 字节的密文正好可以
  assert.equal((await s.push(ticket, { e: b64uEncode(new Uint8Array(2048)) })).status, 200);
  const big = JSON.stringify({ v: 1, ticket, ts: NOW, e: V.e, pad: "x".repeat(9000) });
  assert.equal((await s.pushRaw(big, await s.host.signBody(big), "192.0.2.77")).status, 413);
  const r = await s.call("/v1/push", { method: "POST", headers: { "content-type": "text/plain", "x-gtree-sig": "x".repeat(86) }, body: "{}", ip: "192.0.2.78" });
  assert.equal(r.status, 415);
});

test("推送:每张票每小时 60 条、每天 300 条;另一张票不受影响", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  for (let i = 0; i < LIMITS.pushPerTicketHour; i++) assert.equal((await s.push(ticket)).status, 200);
  assert.deepEqual(await (await s.push(ticket)).json(), { err: "rate_limited" });
  const other = await s.ticketFor();
  assert.equal((await s.push(other.ticket)).status, 200);
  // 一天里每小时都发满:到 300 条为止
  let sent = LIMITS.pushPerTicketHour;
  for (let h = 1; h < 24; h++) {
    s.clock.now = NOW + h * 3601;
    for (;;) {
      const st = (await s.push(ticket)).status;
      if (st !== 200) break;
      sent++;
    }
  }
  assert.equal(sent, LIMITS.pushPerTicketDay);
});

test("推送:同一个 IP 坏请求太多,之后连好请求也先 429(不再解票验签)", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  const ip = "203.0.113.200";
  for (let i = 0; i < LIMITS.badPushPerIpHour; i++) assert.equal((await s.pushRaw("{}", "x".repeat(86), ip)).status, 400);
  assert.equal((await s.push(ticket, {}, ip)).status, 429);
  assert.equal((await s.push(ticket, {}, "203.0.113.201")).status, 200);
  s.clock.now += 3601;
  assert.equal((await s.push(ticket, {}, ip)).status, 200);
});

test("推送:APNs 的各种回答 → 电脑看到的状态", async () => {
  let next: () => Response = () => new Response(null, { status: 200 });
  const s = await setup({ apns: () => next() });
  const { ticket } = await s.ticketFor();
  const reason = (status: number, r: string) => () => new Response(JSON.stringify({ reason: r }), { status });
  const cases: [() => Response, number, unknown][] = [
    [reason(410, "Unregistered"), 410, { err: "gone" }],
    [reason(400, "BadDeviceToken"), 410, { err: "gone" }],
    [reason(400, "DeviceTokenNotForTopic"), 410, { err: "gone" }],
    [reason(400, "BadCollapseId"), 502, { err: "apns", status: 400 }],
    [reason(429, "TooManyRequests"), 502, { err: "apns", status: 429 }],
    [reason(500, "InternalServerError"), 502, { err: "apns", status: 500 }],
    [() => new Response("<html>", { status: 503 }), 502, { err: "apns", status: 503 }],
  ];
  for (const [resp, status, body] of cases) {
    next = resp;
    const r = await s.push(ticket);
    assert.deepEqual([r.status, await r.json()], [status, body]);
  }
  // 连不上(fetch 抛错,比如 Workers 到 APNs 不是 HTTP/2)
  next = () => {
    throw new Error("network");
  };
  assert.deepEqual(await (await s.push(ticket)).json(), { err: "apns", status: 0 });
  // 403 ExpiredProviderToken:清 JWT 缓存
  next = reason(403, "ExpiredProviderToken");
  await s.push(ticket);
  const firstJwt = (s.calls.at(-1)!.init.headers as Record<string, string>).authorization;
  next = () => new Response(null, { status: 200 });
  await s.push(ticket);
  assert.notEqual((s.calls.at(-1)!.init.headers as Record<string, string>).authorization, firstJwt, "重签了");
});

test("推送:Rate Limiting 绑定(配了的话)也会挡", async () => {
  const s = await setup();
  const { ticket } = await s.ticketFor();
  s.env.RL_PUSH = { limit: async () => ({ success: false }) };
  assert.equal((await s.push(ticket)).status, 429);
  s.env.RL_REGISTER = { limit: async () => ({ success: false }) };
  assert.equal((await s.register({ v: 1, token: TOKEN, env: "production", host: s.host.pub, lang: "zh" })).status, 429);
});

test("限流计数:满了先清过期的,再清最早的一半,不会无限长", () => {
  const l = new MemoryLimiter(100);
  for (let i = 0; i < 1000; i++) l.take(NOW, [{ key: `k${i}`, limit: 1, window: 60 }]);
  assert.ok(l.size() <= 100);
  // 过期的先清
  const l2 = new MemoryLimiter(10);
  for (let i = 0; i < 10; i++) l2.take(NOW, [{ key: `a${i}`, limit: 1, window: 1 }]);
  l2.take(NOW + 5, [{ key: "b", limit: 1, window: 60 }]);
  assert.equal(l2.size(), 1);
});
