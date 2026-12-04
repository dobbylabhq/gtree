// 设备用自己的密钥证身份 + 配对校验码(B13 第 5 步②;电脑端见 crates/gtree-remote/src/ident.rs、e2e.rs 的 Binding)。
//
// - 这台手机有一把 Ed25519 密钥,私钥只在手机上(浏览器支持时用 WebCrypto 不可导出的密钥,存取见 device.ts);
//   设备 id = SHA256("gtree-device-id" ‖ 公钥) 前 16 字节的十六进制。
// - 握手时 msg1 的随机数 Np = SHA256("gtree-sas-commit" ‖ Ns)(先承诺),握手后 hello 里亮出 Ns,并对
//   "gtree-device-sig v1" ‖ msg1 ‖ msg2 ‖ device 签名 —— 签的是这一次握手,别的连接拿去用不了。
// - 校验码 = SHA256("gtree-pair-check v2" ‖ k_conf ‖ msg1 ‖ msg2 ‖ Ns) 前 4 字节大端 mod 10000,补成 4 位:
//   每次连接都不同,手机和电脑各自算、显示一致才该允许(中间人两头各握一次手,两边的码对不上)。
// 这个文件只有算法(node 里能测);钥匙放哪由 device.ts 通过 setIdentityProvider 交进来。
import { ed25519, sha256 } from "./vendor/noble";

const enc = new TextEncoder();
const cat = (...parts: Uint8Array[]): Uint8Array => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
};
const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

/** 这台手机的身份:公钥、由它算出的 id、签名(私钥不出来)。 */
export interface Identity {
  pub: Uint8Array;
  id: string;
  sign(msg: Uint8Array): Promise<Uint8Array>;
  /** 钥匙放在哪:`webcrypto` = 浏览器里不可导出的密钥;`noble` = 存储里的种子(没有 WebCrypto Ed25519 时) */
  kind: "webcrypto" | "noble";
}

export function keyId(pub: Uint8Array): string {
  return hex(sha256(cat(enc.encode("gtree-device-id"), pub)).slice(0, 16));
}

/** msg1 里的 Np:对 Ns 的承诺。 */
export const commit = (ns: Uint8Array): Uint8Array => sha256(cat(enc.encode("gtree-sas-commit"), ns));

/** 要签的内容。`device` 是 hello 里的 device 字段原样。 */
export const sigMessage = (msg1: Uint8Array, msg2: Uint8Array, device: string): Uint8Array => cat(enc.encode("gtree-device-sig v1"), msg1, msg2, enc.encode(device));

/** 这次连接的配对校验码(4 位数字)。 */
export function pairCheck(conf: Uint8Array, msg1: Uint8Array, msg2: Uint8Array, ns: Uint8Array): string {
  const d = sha256(cat(enc.encode("gtree-pair-check v2"), conf, msg1, msg2, ns));
  const n = new DataView(d.buffer, d.byteOffset, 4).getUint32(0) % 10000;
  return String(n).padStart(4, "0");
}

// ───── 电脑身份(2026-12,iOS App 阶段 1;电脑端 ident.rs「电脑身份」)─────
// 电脑有一把固定的 Ed25519 密钥,state 里带 `host: {key, sig}`,sig = Ed25519("gtree-host-sig v1" ‖ msg1 ‖ msg2)。
// 手机钉住指纹(链接 v2 的 h=,或老链接第一次连上时记下),之后每条路都要验得过、对得上,否则这条路作废:
// 换路时认得出还是那台电脑(局域网 IP 换手后可能是另一台装了 gtree 的电脑)。

/** 电脑指纹 = SHA256("gtree-host-id" ‖ 公钥) 前 16 字节的十六进制。 */
export function hostFingerprint(pub: Uint8Array): string {
  return hex(sha256(cat(enc.encode("gtree-host-id"), pub)).slice(0, 16));
}

const unhex = (s: string): Uint8Array | null => {
  if (!/^(?:[0-9a-fA-F]{2})*$/.test(s)) return null;
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(s.slice(i * 2, i * 2 + 2), 16);
  return out;
};

/** 验 state 里的 `host`:签名对这次握手成立、`expect`(钉住的指纹)给了就要一致。成功返回指纹,否则 null。 */
export function verifyHost(msg1: Uint8Array, msg2: Uint8Array, host: unknown, expect?: string): string | null {
  const h = host as { key?: unknown; sig?: unknown } | null;
  if (!h || typeof h.key !== "string" || typeof h.sig !== "string") return null;
  const key = unhex(h.key);
  const sig = unhex(h.sig);
  if (!key || key.length !== 32 || !sig || sig.length !== 64) return null;
  let ok = false;
  try {
    // zip215: false = 和电脑的 verify_strict 一样严(小阶点、非规范编码都不认)
    ok = (ed25519.verify as (s: Uint8Array, m: Uint8Array, p: Uint8Array, o?: object) => boolean)(sig, cat(enc.encode("gtree-host-sig v1"), msg1, msg2), key, { zip215: false });
  } catch {
    ok = false;
  }
  if (!ok) return null;
  const fp = hostFingerprint(key);
  if (expect && expect.toLowerCase() !== fp) return null;
  return fp;
}

let provider: (() => Promise<Identity | undefined>) | undefined;
let cached: Promise<Identity | undefined> | undefined;

/** device.ts 启动时交进来「怎么取 / 生成钥匙」。 */
export function setIdentityProvider(p: () => Promise<Identity | undefined>) {
  provider = p;
  cached = undefined;
}

/** 取这台手机的身份(只取一次);没有提供者 / 取不到时 undefined —— 那就按旧手机连(电脑过渡期照样认)。 */
export function currentIdentity(): Promise<Identity | undefined> {
  if (!provider) return Promise.resolve(undefined);
  if (!cached) {
    const p = provider().catch(() => undefined);
    cached = p;
    // 取不到别记住:下次连接再试
    void p.then((v) => {
      if (!v && cached === p) cached = undefined;
    });
  }
  return cached;
}
