// 第 0 步 / 自建后的实测:不经 gtree 电脑,直接对部署好的转发服务走一遍「注册 → 推送」。
//
//   node tools/probe.ts https://push.example.com <设备令牌 hex> [development|production] [zh|en|ja]
//
// 电脑身份用一把临时生成的 Ed25519 钥匙(用完即丢),推送内容是随机推送密钥加密的一句测试话 —— 手机上看到的是
// 转发服务固定表里那句「有 agent 在等你」。设备令牌从真机拿(sandbox 令牌配 development)。
// 结果:200 = APNs 收下了;502 { status: 0 } = Worker 连不上 APNs(多半是不走 HTTP/2,见 README 第 0 步)。

import { createCipheriv, randomBytes } from "node:crypto";
import { b64uEncode, buf, utf8 } from "../src/b64.ts";
import { signedMessage } from "../src/sig.ts";

const [base, token, env = "development", lang = "zh"] = process.argv.slice(2);
if (!base || !token) {
  console.error("用法:node tools/probe.ts <转发服务地址> <设备令牌 hex> [development|production] [zh|en|ja]");
  process.exit(2);
}
const root = base.replace(/\/+$/, "");

const health = await fetch(`${root}/v1/health`);
console.log("health:", health.status, await health.text());

const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
const host = b64uEncode(new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey)));

const reg = await fetch(`${root}/v1/register`, {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ v: 1, token, env, host, lang }),
});
const regBody = (await reg.json()) as { ticket?: string; exp?: number };
console.log("register:", reg.status, regBody.ticket ? `ticket ${regBody.ticket.length} chars, exp ${regBody.exp}` : regBody);
if (!regBody.ticket) process.exit(1);

const key = randomBytes(32);
const nonce = randomBytes(12);
const plain = utf8.encode(JSON.stringify({ title: "probe", body: "gtree push-relay probe", card: "", tab: "", tag: "probe" }));
const c = createCipheriv("chacha20-poly1305", key, nonce, { authTagLength: 16 });
c.setAAD(utf8.encode("gtree-push-e v1"), { plaintextLength: plain.length });
const e = b64uEncode(new Uint8Array(Buffer.concat([nonce, c.update(plain), c.final(), c.getAuthTag()])));

const body = JSON.stringify({ v: 1, ticket: regBody.ticket, ts: Math.floor(Date.now() / 1000), collapse: "probe", e });
const sig = b64uEncode(new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, kp.privateKey, buf(signedMessage(utf8.encode(body))))));
const res = await fetch(`${root}/v1/push`, { method: "POST", headers: { "content-type": "application/json", "x-gtree-sig": sig }, body });
console.log("push:", res.status, await res.text());
