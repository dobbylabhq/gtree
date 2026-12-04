// 生成 test/vectors.json:转发服务(这里)和电脑(gtree-remote 的 apns.rs)两边都读、逐项对拍。
//   node tools/make-vectors.ts > test/vectors.json
// 用的是 node:crypto(和 WebCrypto / Rust RustCrypto 都是独立实现),值全部固定,重跑结果不变。

import { createCipheriv, createPrivateKey, createPublicKey, sign } from "node:crypto";
import { b64uEncode, bytesToHex, utf8 } from "../src/b64.ts";
import { parseTicketKeys, sealTicket } from "../src/ticket.ts";
import { signedMessage } from "../src/sig.ts";

const fill = (n: number, b: number) => new Uint8Array(n).fill(b);
const seq = (n: number, start: number) => Uint8Array.from({ length: n }, (_, i) => (start + i) & 0xff);

// 电脑的 Ed25519 身份(种子 → 公钥)
const hostSeed = fill(32, 0x42);
const pkcs8 = Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), Buffer.from(hostSeed)]);
const hostPriv = createPrivateKey({ key: pkcs8, format: "der", type: "pkcs8" });
const hostPub = new Uint8Array(createPublicKey(hostPriv).export({ format: "der", type: "spki" }).subarray(12));

// 票(转发服务的密钥 + 固定 nonce)
const ticketKey = seq(32, 0x80);
const keys = (await parseTicketKeys(`7:${b64uEncode(ticketKey)}`, "7"))!;
const ticketBody = {
  token: "a1".repeat(32),
  env: "development" as const,
  host: b64uEncode(hostPub),
  lang: "zh" as const,
  iat: 1764830000,
  exp: 1764830000 + 30 * 24 * 3600,
  tid: b64uEncode(seq(8, 1)),
};
const ticketNonce = seq(12, 0x30);
const ticket = await sealTicket(keys, ticketBody, ticketNonce);

// 推送内容加密:nonce(12) ‖ ChaCha20-Poly1305(k_push, 明文, aad = "gtree-push-e v1")
const pushKey = seq(32, 0x10);
const eNonce = seq(12, 0x60);
const plain = JSON.stringify({ title: "feat-x 在等你授权", body: "点开看详情", card: "s1", tab: "t-1", tag: "AAAA" });
const c = createCipheriv("chacha20-poly1305", pushKey, eNonce, { authTagLength: 16 });
c.setAAD(utf8.encode("gtree-push-e v1"), { plaintextLength: utf8.encode(plain).length });
const ct = Buffer.concat([c.update(utf8.encode(plain)), c.final(), c.getAuthTag()]);
const e = b64uEncode(new Uint8Array(Buffer.concat([Buffer.from(eNonce), ct])));

// 请求体(字段顺序固定,电脑那边按同样的顺序拼)+ 签名
const ts = 1764830100;
const collapse = "Xy-_09";
const body = JSON.stringify({ v: 1, ticket, ts, collapse, e });
const sig = b64uEncode(new Uint8Array(sign(null, Buffer.from(signedMessage(utf8.encode(body))), hostPriv)));

console.log(
  JSON.stringify(
    {
      description: "推送转发服务的固定向量(push-relay/tools/make-vectors.ts 生成;push-relay 的测试和 gtree-remote 的 apns.rs 测试都逐项核对)",
      host_seed_hex: bytesToHex(hostSeed),
      host_pub_b64: b64uEncode(hostPub),
      ticket_keys: `7:${b64uEncode(ticketKey)}`,
      ticket_kid: "7",
      ticket_nonce_hex: bytesToHex(ticketNonce),
      ticket_body: ticketBody,
      ticket,
      push_key_b64: b64uEncode(pushKey),
      e_nonce_hex: bytesToHex(eNonce),
      plain,
      e,
      ts,
      collapse,
      body,
      sig_b64: sig,
    },
    null,
    2,
  ),
);
