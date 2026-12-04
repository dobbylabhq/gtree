// 配对用的东西放哪(iOS App 阶段 2,docs/mobile.md 第〇节):App 里放钥匙串(原生模块 `Keychain`,见 secret.ts),
// 网页版 / 别的平台照旧放 nsh 的 Storage。纯逻辑(两个存储都由调用方给),`node remote/secure.test.mjs`。
//
// 老用户升级:Storage 里已有的搬进钥匙串 —— 写进去、读回核对、一样才从 Storage 删;哪一步失败都不删(数据不丢,下次再搬)。
// 读的时候钥匙串优先;钥匙串读不了(出错,不是「没有」)就读 Storage;钥匙串没有、Storage 有(还没搬 / 上次没搬成)就顺手搬一次。
// 写的时候先写钥匙串并读回核对,成功后删掉 Storage 里的旧副本;钥匙串写不进就退回 Storage(并尽量删掉钥匙串里的旧值,免得读到旧的)。

/** 一个键值存储(nsh Storage、钥匙串都包成这个样子)。`get` 没有时给 null,出错时抛。 */
export interface KV {
  get(key: string): Promise<string | null>;
  set(key: string, value: string): Promise<void>;
  remove(key: string): Promise<void>;
}

/** 要放钥匙串的键:连接配置(连接码、路线、电脑指纹、上一台电脑)、升级前的老设备 id、设备签名钥匙的种子。 */
export const SECRET_KEYS = ["gtree.remote", "gtree.device", "gtree.device.seed"] as const;

/** 搬一条的结果:moved = 搬好了;already = 钥匙串里本来就有(明文那份删了);none = 明文里没有;failed = 没搬成(明文留着)。 */
export type MoveResult = "moved" | "already" | "none" | "failed";

/** 把 `plain` 里的 `key` 搬进 `secure`。钥匙串里已经有了(上次搬完没删成 / 之后又写过)以钥匙串为准,明文那份删掉。 */
export async function moveOne(key: string, secure: KV, plain: KV): Promise<MoveResult> {
  let pv: string | null;
  try {
    pv = await plain.get(key);
  } catch {
    return "failed";
  }
  if (pv === null) return "none";
  let sv: string | null;
  try {
    sv = await secure.get(key);
  } catch {
    return "failed";
  }
  let res: MoveResult = "already";
  if (sv === null) {
    try {
      await secure.set(key, pv);
      sv = await secure.get(key);
    } catch {
      return "failed";
    }
    // 读回来不一样(写进去又没了 / 被截断):当没搬成,明文留着
    if (sv !== pv) return "failed";
    res = "moved";
  }
  try {
    await plain.remove(key);
  } catch {
    // 删不掉:下次打开再删(钥匙串里已经有了,读的时候它优先)
  }
  return res;
}

/** 启动时把 `keys` 都搬一遍(钥匙串不可用时什么都不做)。 */
export async function migrateAll(keys: readonly string[], secure: KV | undefined, plain: KV): Promise<Record<string, MoveResult>> {
  const out: Record<string, MoveResult> = {};
  if (!secure) return out;
  for (const k of keys) out[k] = await moveOne(k, secure, plain);
  return out;
}

/** 合起来的存储:有钥匙串(`secure`)就以它为主、Storage 兜底;没有就是 Storage 本身。 */
export function secureStore(secure: KV | undefined, plain: KV): KV {
  if (!secure) return plain;
  return {
    async get(key) {
      let sv: string | null;
      try {
        sv = await secure.get(key);
      } catch {
        // 钥匙串这会儿读不了(比如出错):用明文里的(如果有),别当成「没有」
        return plain.get(key);
      }
      if (sv !== null) return sv;
      const pv = await plain.get(key);
      if (pv !== null) await moveOne(key, secure, plain);
      return pv;
    },
    async set(key, value) {
      try {
        await secure.set(key, value);
        if ((await secure.get(key)) !== value) throw new Error("keychain read-back mismatch");
      } catch {
        // 钥匙串写不进:退回明文;钥匙串里要是还留着旧值,读的时候会先读到它 —— 尽量删掉
        try {
          await secure.remove(key);
        } catch {
          /* 删不掉也只能这样 */
        }
        await plain.set(key, value);
        return;
      }
      try {
        await plain.remove(key);
      } catch {
        /* 明文里的旧副本下次搬的时候再删(钥匙串优先) */
      }
    },
    async remove(key) {
      let err: unknown;
      for (const s of [secure, plain]) {
        try {
          await s.remove(key);
        } catch (e) {
          err ??= e;
        }
      }
      if (err !== undefined) throw err;
    },
  };
}
