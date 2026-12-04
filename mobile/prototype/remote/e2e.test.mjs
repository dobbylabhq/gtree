// e2e 的对拍测试:`node remote/e2e.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
// 1) remote/e2e-vectors.json(桌面 Rust 生成的固定向量):手机端(noble)算出的共享密钥、三把密钥、msg3 / msg4、各个数据帧必须逐字节一致;
// 2) 随机对拍:手机端的实现和 node:crypto 独立算的比(密钥、确认、加解密)。
import crypto from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const dir = `${tmpdir()}/gtree-e2e-test-${process.pid}`;
const entry = `${dir}-entry.ts`;
writeFileSync(entry, `export * from ${JSON.stringify(here + "e2e.ts")}; export { x25519, sha256 } from ${JSON.stringify(here + "vendor/noble.ts")};`);
const out = `${dir}.mjs`;
await build({ entryPoints: [entry], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error", external: ["buffer"] });
const e = await import(pathToFileURL(out).href);
const hex = (b) => Buffer.from(b).toString("hex");
const unhex = (s) => new Uint8Array(Buffer.from(s, "hex"));
let fails = 0;
const eq = (name, a, b) => { const ok = hex(a) === hex(b); if (!ok) { fails++; console.log("FAIL", name, "\n  got ", hex(a), "\n  want", hex(b)); } else console.log("ok  ", name); };

// ── 1) 桌面向量 ──
const v = JSON.parse(readFileSync(`${here}e2e-vectors.json`, "utf8"));
const msg1 = unhex(v.msg1_hex), msg2 = unhex(v.msg2_hex);
eq("client public", e.x25519.getPublicKey(unhex(v.client_private_hex)), unhex(v.client_public_hex));
const shared = e.x25519.getSharedSecret(unhex(v.client_private_hex), unhex(v.server_public_hex));
eq("shared", shared, unhex(v.shared_hex));
eq("salt", e.sha256(new TextEncoder().encode("gtree-e2e-salt" + v.code)), unhex(v.salt_hex));
const k = e.deriveKeys(shared, v.code, msg1, msg2);
eq("k_c2s", k.c2s, unhex(v.k_c2s_hex));
eq("k_s2c", k.s2c, unhex(v.k_s2c_hex));
eq("k_conf", k.conf, unhex(v.k_conf_hex));
eq("msg3", Uint8Array.of(3, ...e.confirmMac(k.conf, "client", msg1, msg2)), unhex(v.msg3_hex));
eq("msg4", Uint8Array.of(4, ...e.confirmMac(k.conf, "server", msg1, msg2)), unhex(v.msg4_hex));
const enc = new TextEncoder();
for (const f of v.c2s_frames) {
  eq(`c2s #${f.counter} seal`, e.sealFrame(k.c2s, f.counter, enc.encode(f.plaintext)), unhex(f.frame));
}
for (const f of v.s2c_frames) {
  eq(`s2c #${f.counter} open`, e.openFrame(k.s2c, f.counter, unhex(f.frame)), enc.encode(f.plaintext));
  let bad = false; try { e.openFrame(k.s2c, f.counter + 1, unhex(f.frame)); } catch { bad = true; }
  if (!bad) { fails++; console.log("FAIL replay/out-of-order frame was accepted"); } else console.log("ok   wrong counter rejected");
}

// ── 2) 随机对拍(node:crypto) ──
const SPKI = Buffer.from("302a300506032b656e032100", "hex");
for (let i = 0; i < 20; i++) {
  const code = crypto.randomBytes(32).toString("hex");
  const a = crypto.generateKeyPairSync("x25519"), d = crypto.generateKeyPairSync("x25519");
  const P = a.publicKey.export({ type: "spki", format: "der" }).subarray(-32), D = d.publicKey.export({ type: "spki", format: "der" }).subarray(-32);
  const m1 = Buffer.concat([Buffer.from([1]), P, crypto.randomBytes(32)]), m2 = Buffer.concat([Buffer.from([2]), D, crypto.randomBytes(32)]);
  const sh = crypto.diffieHellman({ privateKey: a.privateKey, publicKey: crypto.createPublicKey({ key: Buffer.concat([SPKI, D]), format: "der", type: "spki" }) });
  const salt = crypto.createHash("sha256").update("gtree-e2e-salt" + code).digest();
  const okm = Buffer.from(crypto.hkdfSync("sha256", sh, salt, Buffer.concat([Buffer.from("gtree-e2e v1"), P, D, m1.subarray(33), m2.subarray(33)]), 96));
  const kk = e.deriveKeys(new Uint8Array(sh), code, new Uint8Array(m1), new Uint8Array(m2));
  const ok = hex(kk.c2s) === okm.subarray(0, 32).toString("hex") && hex(kk.s2c) === okm.subarray(32, 64).toString("hex") && hex(kk.conf) === okm.subarray(64).toString("hex");
  const n = Math.floor(Math.random() * 1e6), plain = Buffer.from('{"t":"req","id":"1"}');
  const nonce = Buffer.alloc(12); nonce.writeBigUInt64BE(BigInt(n), 4);
  const c = crypto.createCipheriv("chacha20-poly1305", okm.subarray(0, 32), nonce, { authTagLength: 16 }); c.setAAD(Buffer.from([0x10]));
  const sealed = Buffer.concat([Buffer.from([0x10]), c.update(plain), c.final(), c.getAuthTag()]);
  if (!ok || hex(e.sealFrame(kk.c2s, n, new Uint8Array(plain))) !== sealed.toString("hex")) { fails++; console.log("FAIL random #" + i); }
}
console.log(fails ? "random: some failed" : "ok   20 random handshakes / frames match node:crypto");
// ── 3) 电脑拒绝开 WS(wserr 带 status):socket 记下状态码,终端连接据此认出「终端没了、别再重连」 ──
{
  const sock = new e.ChanSocketImpl(() => {}, () => {});
  let closed = 0;
  sock.onclose = () => closed++;
  sock.closedByPeer(404);
  const ok3 = sock.rejected === 404 && closed === 1;
  if (!ok3) fails++;
  console.log(ok3 ? "ok  " : "FAIL", "rejected 404 → onclose once, rejected=404");
  const plain = new e.ChanSocketImpl(() => {}, () => {});
  plain.closedByPeer();
  if (plain.rejected !== undefined) fails++;
  console.log(plain.rejected === undefined ? "ok  " : "FAIL", "plain close has no status");
}
if (fails) { console.log(fails, "failed"); process.exit(1); } else console.log("all ok");
