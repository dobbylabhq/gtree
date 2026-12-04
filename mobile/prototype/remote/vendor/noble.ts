// noble 三个库(@noble/curves x25519 / ed25519、@noble/hashes hkdf / sha256 / hmac、@noble/ciphers chacha20poly1305)的带类型出口。
// 库本身是打好的单文件 noble.gen.ts(生成的、不查类型),这里只给用到的几个函数标上签名。
import * as n from "./noble.gen";

type Bytes = Uint8Array;
export const x25519 = n.x25519 as unknown as {
  utils: { randomSecretKey(): Bytes };
  getPublicKey(secret: Bytes): Bytes;
  getSharedSecret(secret: Bytes, peerPublic: Bytes): Bytes;
};
export const ed25519 = n.ed25519 as unknown as {
  utils: { randomSecretKey(): Bytes };
  getPublicKey(secret: Bytes): Bytes;
  sign(msg: Bytes, secret: Bytes): Bytes;
  verify(sig: Bytes, msg: Bytes, pub: Bytes): boolean;
};
export const sha256 = n.sha256 as unknown as { (msg: Bytes): Bytes; blockLen: number; outputLen: number };
export const hkdf = n.hkdf as unknown as (hash: unknown, ikm: Bytes, salt: Bytes, info: Bytes, length: number) => Bytes;
export const hmac = n.hmac as unknown as (hash: unknown, key: Bytes, msg: Bytes) => Bytes;
export const chacha20poly1305 = n.chacha20poly1305 as unknown as (key: Bytes, nonce: Bytes, aad?: Bytes) => { encrypt(plain: Bytes): Bytes; decrypt(sealed: Bytes): Bytes };
