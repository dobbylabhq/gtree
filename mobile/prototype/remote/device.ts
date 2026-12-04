// 设备身份(B13 第 5 步②,约定见 ident.ts):这台手机有一把 Ed25519 密钥,设备 id = 公钥哈希;名字从 UA 推一个人看得懂的(「iPhone - Safari」)。
// 请求头只能放 ASCII,所以分隔符用 " - ",界面上电脑那边自己决定怎么显示。
//
// 钥匙放哪(按顺序找,找到就一直用它,身份不能变):
//   1) IndexedDB 里的 WebCrypto 不可导出密钥(浏览器支持 Ed25519 时新生成的都放这;私钥连这个页面自己的脚本都导不出来)
//   2) 存下来的种子(`gtree.device.seed`,浏览器 / App 没有 WebCrypto Ed25519 或 IndexedDB 时),用 noble 签。
//      App 里存钥匙串、网页版存 Storage(secret.ts;老版本存在 Storage 里的第一次打开时搬进钥匙串)
// 升级前生成的随机 id(`gtree.device`)保留着:hello 的 device 字段继续报它 —— 新电脑据此把老记录绑到这把钥匙(不用重新配对),
// 老电脑照旧按它认。
import { platform } from "nsh";
import { secrets } from "./secret";
import { ed25519 } from "./vendor/noble";
import { type Identity, keyId, setIdentityProvider } from "./ident";

const KEY = "gtree.device";
const SEED = "gtree.device.seed";
const IDB = "gtree-ident";
const STORE = "keys";

const toHex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const fromHex = (s: string) => new Uint8Array((s.match(/../g) ?? []).map((h) => parseInt(h, 16)));

export function deviceNameFromUA(ua: string | undefined): string {
  if (!ua) return platform.os === "ios" ? "iPhone - gtree" : "Phone";
  const os = /iPhone/.test(ua) ? "iPhone" : /iPad/.test(ua) ? "iPad" : /Android/.test(ua) ? "Android" : /Macintosh|Mac OS X/.test(ua) ? "Mac" : /Windows/.test(ua) ? "Windows" : /Linux|X11/.test(ua) ? "Linux" : "Phone";
  const br = /Edg\//.test(ua) ? "Edge" : /OPR\//.test(ua) ? "Opera" : /FxiOS|Firefox/.test(ua) ? "Firefox" : /CriOS|Chrome/.test(ua) ? "Chrome" : /Safari/.test(ua) ? "Safari" : "Browser";
  return `${os} - ${br}`;
}

/** hello 里报的 device:升级前配对过的老 id(有就用它),否则是公钥算出的 id。都拿不到(存储不可用)时退回一次性随机 id。 */
export async function deviceId(): Promise<string> {
  try {
    const old = await secrets.get(KEY);
    if (old && /^[0-9a-f]{32}$/.test(old)) return old;
  } catch {
    /* 读不到就看钥匙 */
  }
  const ident = await loadIdentity();
  if (ident) return ident.id;
  const b = new Uint8Array(16);
  crypto.getRandomValues(b);
  return toHex(b);
}

// ───────── WebCrypto + IndexedDB ─────────

// nsh 的类型里没有 IndexedDB(App 里也不一定有这个 API):按需从 globalThis 拿,拿不到就走下面的种子
type Key = Parameters<typeof crypto.subtle.sign>[1];
type Stored = { priv: Key; pub: Uint8Array };
interface Req<T> {
  result: T;
}
interface Store {
  get(k: string): Req<unknown>;
  put(v: unknown, k: string): Req<unknown>;
}
interface Db {
  createObjectStore(n: string): void;
  transaction(n: string, mode: "readonly" | "readwrite"): { objectStore(n: string): Store; oncomplete: (() => void) | null; onerror: (() => void) | null; onabort: (() => void) | null; error: unknown };
  close(): void;
}
interface OpenReq {
  result: Db;
  error: unknown;
  onupgradeneeded: (() => void) | null;
  onerror: (() => void) | null;
  onsuccess: (() => void) | null;
}
const indexedDB = (globalThis as unknown as { indexedDB?: { open(name: string, v: number): OpenReq } }).indexedDB;

function idb<T>(mode: "readonly" | "readwrite", f: (s: Store) => Req<unknown>): Promise<T> {
  return new Promise((resolve, reject) => {
    if (!indexedDB) return reject(new Error("no indexedDB"));
    const open = indexedDB.open(IDB, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(STORE);
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result;
      const tx = db.transaction(STORE, mode);
      const r = f(tx.objectStore(STORE));
      tx.oncomplete = () => {
        db.close();
        resolve(r.result as T);
      };
      tx.onerror = tx.onabort = () => {
        db.close();
        reject(tx.error);
      };
    };
  });
}

const hasWebCrypto = () => !!indexedDB && typeof crypto !== "undefined" && !!crypto.subtle;

function webIdentity(s: Stored): Identity {
  return {
    pub: s.pub,
    id: keyId(s.pub),
    kind: "webcrypto",
    sign: async (msg) => new Uint8Array(await crypto.subtle.sign("Ed25519", s.priv, msg as unknown as BufferSource)),
  };
}

async function webLoad(): Promise<Identity | undefined> {
  if (!hasWebCrypto()) return undefined;
  const s = await idb<Stored | undefined>("readonly", (st) => st.get("device"));
  return s && s.priv && s.pub?.length === 32 ? webIdentity(s) : undefined;
}

async function webCreate(): Promise<Identity | undefined> {
  if (!hasWebCrypto()) return undefined;
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, false, ["sign", "verify"])) as unknown as { privateKey: Key; publicKey: Key };
  const pub = new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey));
  await idb("readwrite", (st) => st.put({ priv: kp.privateKey, pub }, "device"));
  // 存进去了再用(有的环境 put 成功、读回来却没有):读回失败就当这条路不通
  return webLoad();
}

// ───────── noble + 存下来的种子(App:钥匙串;网页:Storage) ─────────

function nobleIdentity(seed: Uint8Array): Identity {
  const pub = ed25519.getPublicKey(seed);
  return { pub, id: keyId(pub), kind: "noble", sign: async (msg) => ed25519.sign(msg, seed) };
}

async function nobleLoad(): Promise<Identity | undefined> {
  const s = await secrets.get(SEED);
  return s && /^[0-9a-f]{64}$/.test(s) ? nobleIdentity(fromHex(s)) : undefined;
}

async function nobleCreate(): Promise<Identity | undefined> {
  const seed = ed25519.utils.randomSecretKey();
  await secrets.set(SEED, toHex(seed));
  // 同样读回核对:存不下的话每次打开都是新身份,还不如按旧手机连
  return nobleLoad();
}

const attempt = async <T,>(f: () => Promise<T>): Promise<T | undefined> => {
  try {
    return await f();
  } catch {
    return undefined;
  }
};

let loading: Promise<Identity | undefined> | undefined;

/** 取 / 生成这台手机的钥匙。已有的优先(身份不能变),新生成的优先 WebCrypto 不可导出。 */
export function loadIdentity(): Promise<Identity | undefined> {
  if (!loading) {
    loading = (async () => (await attempt(webLoad)) ?? (await attempt(nobleLoad)) ?? (await attempt(webCreate)) ?? (await attempt(nobleCreate)))();
    void loading.then((v) => {
      if (!v) loading = undefined;
    });
  }
  return loading;
}

setIdentityProvider(loadIdentity);
