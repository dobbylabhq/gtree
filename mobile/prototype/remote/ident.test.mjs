// 设备签名 / 配对校验码:`node remote/ident.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
// 1) ident-vectors.json(桌面 Rust 生成):公钥、设备 id、承诺、两种签名、校验码逐项一致;
// 2) WebCrypto 的 Ed25519 签名和 noble 互认(手机上两种钥匙都可能用到);
// 3) 加密通道 + 假电脑:hello 带的签名验得过、ns 对得上承诺、校验码两边一致且每次连接不同;
//    电脑旧(proto 2)时手机不自己算校验码(显示电脑给的);没有钥匙时按旧手机连(不带 key)。
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-ident-test-${process.pid}.mjs`;
await build({
  stdin: { contents: 'export * from "./e2e"; export * from "./ident"; export { x25519, ed25519 } from "./vendor/noble";', resolveDir: here, loader: "ts" },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: out,
  logLevel: "error",
});
const m = await import(pathToFileURL(out).href);
const hex = (b) => Buffer.from(b).toString("hex");
const unhex = (s) => new Uint8Array(Buffer.from(s, "hex"));
const cat = (...a) => {
  const o = new Uint8Array(a.reduce((n, x) => n + x.length, 0));
  let i = 0;
  for (const x of a) (o.set(x, i), (i += x.length));
  return o;
};
let fails = 0;
const eq = (name, a, b) => {
  const ok = JSON.stringify(a) === JSON.stringify(b);
  if (!ok) fails++;
  console.log(ok ? "ok  " : "FAIL", name, ok ? "" : `\n  got  ${JSON.stringify(a)}\n  want ${JSON.stringify(b)}`);
};

// ── 1) 桌面向量 ──
const v = JSON.parse(readFileSync(`${here}ident-vectors.json`, "utf8"));
const msg1 = unhex(v.msg1_hex), msg2 = unhex(v.msg2_hex), ns = unhex(v.ns_hex), seed = unhex(v.seed_hex);
eq("承诺", hex(m.commit(ns)), v.commit_hex);
eq("msg1 里的 Np 就是承诺", hex(msg1.slice(33, 65)), v.commit_hex);
const pub = m.ed25519.getPublicKey(seed);
eq("公钥", hex(pub), v.pub_hex);
eq("设备 id", m.keyId(pub), v.key_id);
eq("签名(新 id)", hex(m.ed25519.sign(m.sigMessage(msg1, msg2, v.key_id), seed)), v.sig_new_hex);
eq("签名(老 id)", hex(m.ed25519.sign(m.sigMessage(msg1, msg2, v.legacy), seed)), v.sig_legacy_hex);
const shared = m.x25519.getSharedSecret(unhex(v.client_private_hex), msg2.slice(1, 33));
const keys = m.deriveKeys(shared, v.code, msg1, msg2);
eq("校验码", m.pairCheck(keys.conf, msg1, msg2, ns), v.check);
// 电脑身份(2026-12):电脑 Rust 签的,手机验得过、指纹一致;改一位 / 钉错指纹就验不过
const host = { key: v.host_key_hex, sig: v.host_sig_hex };
eq("电脑指纹", m.hostFingerprint(unhex(v.host_key_hex)), v.host_fp);
eq("电脑签名验得过(钉了指纹)", m.verifyHost(msg1, msg2, host, v.host_fp), v.host_fp);
eq("指纹大写也认", m.verifyHost(msg1, msg2, host, v.host_fp.toUpperCase()), v.host_fp);
eq("钉的是另一台电脑:不认", m.verifyHost(msg1, msg2, host, "0".repeat(32)), null);
const badSig = v.host_sig_hex.slice(0, -2) + (v.host_sig_hex.endsWith("00") ? "01" : "00");
eq("签名改一位:不认", m.verifyHost(msg1, msg2, { ...host, sig: badSig }, undefined), null);
eq("拿到别的握手上:不认", m.verifyHost(msg2, msg1, host, undefined), null);
eq("设备签名冒充电脑签名:不认", m.verifyHost(msg1, msg2, { key: v.pub_hex, sig: v.sig_new_hex }, undefined), null);
eq("缺字段 / 不是十六进制:不认", [m.verifyHost(msg1, msg2, {}, undefined), m.verifyHost(msg1, msg2, { key: "zz", sig: "zz" }, undefined), m.verifyHost(msg1, msg2, null, undefined)], [null, null, null]);

// ── 2) WebCrypto ↔ noble ──
{
  const kp = await crypto.subtle.generateKey({ name: "Ed25519" }, false, ["sign", "verify"]);
  eq("WebCrypto 私钥不可导出", kp.privateKey.extractable, false);
  const wpub = new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey));
  const msg = m.sigMessage(msg1, msg2, "x".repeat(32));
  const wsig = new Uint8Array(await crypto.subtle.sign("Ed25519", kp.privateKey, msg));
  eq("WebCrypto 签的 noble 验得过", m.ed25519.verify(wsig, msg, wpub), true);
  const key = await crypto.subtle.importKey("raw", pub, { name: "Ed25519" }, true, ["verify"]);
  eq("noble 签的 WebCrypto 验得过", await crypto.subtle.verify("Ed25519", key, m.ed25519.sign(msg, seed), msg), true);
}

// ── 3) 通道 + 假电脑 ──
const CODE = "the-code";
let desk = { proto: 3 };
const seen = [];
class FakeWS {
  constructor(url) {
    this.url = url;
    this.readyState = 0;
    setTimeout(() => {
      this.readyState = 1;
      this.onopen?.();
    }, 2);
  }
  close() {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.onclose?.();
  }
  send(data) {
    const d = new Uint8Array(data);
    setTimeout(() => this._serve(d), 1);
  }
  _serve(d) {
    if (this.readyState !== 1) return;
    if (d[0] === 1) {
      this.msg1 = d;
      const sk = m.x25519.utils.randomSecretKey();
      this.msg2 = cat(Uint8Array.of(2), m.x25519.getPublicKey(sk), crypto.getRandomValues(new Uint8Array(32)));
      this.keys = m.deriveKeys(m.x25519.getSharedSecret(sk, d.slice(1, 33)), CODE, d, this.msg2);
      this.onmessage?.({ data: this.msg2.buffer });
    } else if (d[0] === 3) {
      this.onmessage?.({ data: cat(Uint8Array.of(4), m.confirmMac(this.keys.conf, "server", this.msg1, this.msg2)).buffer });
      this.rn = 0;
      this.sn = 0;
    } else if (d[0] === 0x10) {
      const h = JSON.parse(new TextDecoder().decode(m.openFrame(this.keys.c2s, this.rn++, d)));
      if (h.t !== "hello") return;
      // 电脑这边验:签名、承诺,自己算校验码
      let check;
      if (h.key) {
        const ok = m.ed25519.verify(unhex(h.sig), m.sigMessage(this.msg1, this.msg2, h.device), unhex(h.key));
        const commitOk = hex(m.commit(unhex(h.ns))) === hex(this.msg1.slice(33, 65));
        check = m.pairCheck(this.keys.conf, this.msg1, this.msg2, unhex(h.ns));
        seen.push({ hello: h, ok, commitOk, check });
      } else seen.push({ hello: h });
      const reply = { t: "state", state: "pending", proto: desk.proto, min: 1, check: check ?? "1234" };
      this.onmessage?.({ data: m.sealFrame(this.keys.s2c, this.sn++, new TextEncoder().encode(JSON.stringify(reply))).buffer });
    }
  }
}
globalThis.WebSocket = FakeWS;

const ident = (() => {
  const p = m.ed25519.getPublicKey(seed);
  return { pub: p, id: m.keyId(p), kind: "noble", sign: async (msg) => m.ed25519.sign(msg, seed) };
})();
const connect = async (device) => {
  const ch = new m.E2EChannel("http://10.0.0.2:7788", CODE, device, "iPhone");
  await ch.ensure();
  const s = seen.at(-1);
  ch.close();
  return { ch, s };
};

m.setIdentityProvider(async () => ident);
{
  const { ch, s } = await connect(undefined);
  eq("新手机:device 报公钥算出的 id", s.hello.device, ident.id);
  eq("签名验得过、ns 对得上承诺", [s.ok, s.commitOk], [true, true]);
  eq("手机自己算的校验码 = 电脑算的", ch.pairCheck, s.check);
  const again = await connect(undefined);
  eq("每次连接校验码不同(撞上概率 1/10000)", again.ch.pairCheck !== ch.pairCheck, true);
}
{
  const legacy = "0123456789abcdef0123456789abcdef";
  const { s } = await connect(legacy);
  eq("老手机升级后:device 仍报老 id、签名覆盖它", [s.hello.device, s.ok, s.hello.key], [legacy, true, hex(ident.pub)]);
}
desk = { proto: 2 };
{
  const { ch, s } = await connect(undefined);
  eq("老电脑:照样带签名(它不看)、手机不自己算校验码", [!!s.hello.key, ch.pairCheck], [true, undefined]);
}
desk = { proto: 3 };
m.setIdentityProvider(async () => undefined);
{
  const { ch, s } = await connect("0123456789abcdef0123456789abcdef");
  eq("没有钥匙:按旧手机连(不带 key)", [s.hello.key, ch.pairCheck], [undefined, undefined]);
}
m.setIdentityProvider(async () => ({ ...ident, sign: async () => { throw new Error("no"); } }));
{
  const { s } = await connect("0123456789abcdef0123456789abcdef");
  eq("签不了:也按旧手机连", s.hello.key, undefined);
}

console.log(fails ? `${fails} 项失败` : "全部通过");
process.exit(fails ? 1 : 0);
