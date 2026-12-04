// 电脑对推送请求的签名:X-Gtree-Sig = base64url(Ed25519(电脑私钥, "gtree-push v1\n" ‖ 请求体原字节))。
// 公钥取票里的 `h`(手机注册时报的、配对时已经钉过指纹的那台电脑)。签的是请求体原字节:验过之后才解析,
// 拿去验的和拿去用的是同一串字节。

import { b64uDecode, buf, utf8 } from "./b64.ts";

export const SIG_PREFIX = utf8.encode("gtree-push v1\n");

export function signedMessage(body: Uint8Array): Uint8Array {
  const m = new Uint8Array(SIG_PREFIX.length + body.length);
  m.set(SIG_PREFIX, 0);
  m.set(body, SIG_PREFIX.length);
  return m;
}

/** 验签。公钥 / 签名格式不对、验不过都返回 false。 */
export async function verifyPushSig(hostB64: string, body: Uint8Array, sigB64: string): Promise<boolean> {
  const pub = b64uDecode(hostB64);
  const sig = b64uDecode(sigB64);
  if (!pub || pub.length !== 32 || !sig || sig.length !== 64) return false;
  try {
    const key = await crypto.subtle.importKey("raw", buf(pub), { name: "Ed25519" }, false, ["verify"]);
    return await crypto.subtle.verify({ name: "Ed25519" }, key, buf(sig), buf(signedMessage(body)));
  } catch {
    return false;
  }
}
