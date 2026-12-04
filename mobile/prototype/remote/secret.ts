// 配对用的东西实际存哪(规则在 secure.ts):iOS App 里是钥匙串(原生模块,mobile/prototype/native),网页版 / 别处是 nsh 的 Storage。
// 只有 boot.ts(连接配置)和 device.ts(设备身份)用它;终端缓存、首屏快照这些不是凭据,照旧放 Storage。
import { Storage } from "nsh";
import { Keychain } from "gtree/native";
import { migrateAll, SECRET_KEYS, secureStore, type KV } from "./secure";

const plain: KV = {
  get: (k) => Storage.getItem(k),
  set: (k, v) => Storage.setItem(k, v),
  remove: (k) => Storage.removeItem(k),
};

function keychain(): KV | undefined {
  try {
    if (!Keychain.available()) return undefined;
  } catch {
    return undefined;
  }
  // 出错照样抛给 secure.ts(它决定退回 Storage),这里只记一行:钥匙串用不了时要看得出为什么(比如没签 application-identifier)
  const logged = <T,>(what: string, f: () => T): T => {
    try {
      return f();
    } catch (e) {
      console.warn(`[secrets] keychain ${what} failed: ${String(e)}`);
      throw e;
    }
  };
  return {
    get: async (k) => logged("get", () => Keychain.get(k) ?? null),
    set: async (k, v) => logged("set", () => Keychain.set(k, v)),
    remove: async (k) => logged("remove", () => Keychain.remove(k)),
  };
}

const kc = keychain();

/** 配对用的存储:App 里钥匙串优先、Storage 兜底;网页版就是 Storage。 */
export const secrets: KV = secureStore(kc, plain);

/** 存在钥匙串里吗(设置页 / 日志用)。 */
export const secretsInKeychain = () => !!kc;

let migrating: Promise<void> | undefined;
/** 启动时把老版本存在 Storage 里的搬进钥匙串(只做一次;搬不成的下次打开再搬,数据不丢)。 */
export function migrateSecrets(): Promise<void> {
  migrating ??= migrateAll(SECRET_KEYS, kc, plain).then(
    (r) => {
      const moved = Object.entries(r).filter(([, v]) => v !== "none");
      if (moved.length) console.log(`[secrets] keychain: ${moved.map(([k, v]) => `${k}=${v}`).join(", ")}`);
    },
    () => {},
  );
  return migrating;
}
