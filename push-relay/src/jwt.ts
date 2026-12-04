// APNs 的 token-based 认证:JWT(ES256),header { alg: "ES256", kid: 钥匙 id },claims { iss: 团队 id, iat }。
// Apple 要求 20–60 分钟换一次,换得太勤会被拒(TooManyProviderTokenUpdates)。Worker 有很多个实例,各自缓存:
// iat 取「当前时间按 30 分钟取整」,所有实例同一时段算出的 iat 相同,不会被当成频繁更换。

import { b64uEncode, buf, utf8 } from "./b64.ts";

export const JWT_PERIOD = 30 * 60;

export interface ApnsKey {
  keyId: string;
  teamId: string;
  /** .p8 文件内容(PKCS#8 PEM) */
  p8: string;
}

/** PEM(-----BEGIN PRIVATE KEY-----)→ ES256 签名钥匙。格式不对抛错(配置问题,调用方回 500)。 */
export async function importP8(pem: string): Promise<CryptoKey> {
  const body = pem.replace(/-----(BEGIN|END) PRIVATE KEY-----/g, "").replace(/\s+/g, "");
  const der = Uint8Array.from(atob(body), (c) => c.charCodeAt(0));
  return crypto.subtle.importKey("pkcs8", buf(der), { name: "ECDSA", namedCurve: "P-256" }, false, ["sign"]);
}

export async function makeJwt(key: CryptoKey, keyId: string, teamId: string, iat: number): Promise<string> {
  const header = b64uEncode(utf8.encode(JSON.stringify({ alg: "ES256", kid: keyId })));
  const claims = b64uEncode(utf8.encode(JSON.stringify({ iss: teamId, iat })));
  const input = `${header}.${claims}`;
  // WebCrypto 的 ECDSA 签名本来就是 JWS 要的 r ‖ s(各 32 字节),不用转 DER
  const sig = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, buf(utf8.encode(input))));
  return `${input}.${b64uEncode(sig)}`;
}

/** 按「钥匙 id」缓存 JWT。实例内存里,实例回收就没了(下一次再算,iat 还是同一个整点)。 */
export class JwtCache {
  private keys = new Map<string, Promise<CryptoKey>>();
  private tokens = new Map<string, { iat: number; jwt: string }>();

  async get(k: ApnsKey, now: number): Promise<string> {
    const iat = Math.floor(now / JWT_PERIOD) * JWT_PERIOD;
    const id = `${k.teamId}/${k.keyId}`;
    const hit = this.tokens.get(id);
    if (hit && hit.iat === iat) return hit.jwt;
    let key = this.keys.get(id);
    if (!key) {
      key = importP8(k.p8);
      this.keys.set(id, key);
      key.catch(() => this.keys.delete(id));
    }
    const jwt = await makeJwt(await key, k.keyId, k.teamId, iat);
    this.tokens.set(id, { iat, jwt });
    return jwt;
  }

  /** APNs 说令牌不对 / 过期(403 InvalidProviderToken / ExpiredProviderToken):下次重算。 */
  invalidate(k: ApnsKey): void {
    this.tokens.delete(`${k.teamId}/${k.keyId}`);
  }
}
