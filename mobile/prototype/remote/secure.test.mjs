// 配对用的东西从 Storage 搬进钥匙串 / 钥匙串不可用时退回(iOS App 阶段 2,remote/secure.ts)。
// `node remote/secure.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-secure-test-${process.pid}.mjs`;
await build({ entryPoints: [`${here}secure.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error" });
const m = await import(pathToFileURL(out).href);
let fails = 0;
const eq = (name, got, want) => {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) {
    fails++;
    console.log("FAIL", name, "got", g, "want", w);
  } else console.log("ok  ", name);
};

/** 内存里的存储;`fail` 里列的操作抛错(模拟钥匙串出错),`lossy` = 写进去读回来是别的(模拟写坏) */
function store(init = {}, opts = {}) {
  const mem = new Map(Object.entries(init));
  const s = {
    mem,
    fail: new Set(opts.fail ?? []),
    lossy: !!opts.lossy,
    async get(k) {
      if (s.fail.has("get")) throw new Error("get failed");
      return mem.has(k) ? mem.get(k) : null;
    },
    async set(k, v) {
      if (s.fail.has("set")) throw new Error("set failed");
      mem.set(k, s.lossy ? v.slice(0, 3) : v);
    },
    async remove(k) {
      if (s.fail.has("remove")) throw new Error("remove failed");
      mem.delete(k);
    },
  };
  return s;
}
const obj = (s) => Object.fromEntries(s.mem);
const CFG = JSON.stringify({ base: "http://192.168.1.5:17353", key: "CODE", hostFp: "00112233445566778899aabbccddeeff" });

eq("要放钥匙串的键", m.SECRET_KEYS, ["gtree.remote", "gtree.device", "gtree.device.seed"]);

// ── 搬迁
{
  const plain = store({ "gtree.remote": CFG, "gtree.device.seed": "ab".repeat(32), "gtree.tl.x": "终端缓存" });
  const kc = store();
  const r = await m.migrateAll(m.SECRET_KEYS, kc, plain);
  eq("老用户升级:搬进钥匙串", r, { "gtree.remote": "moved", "gtree.device": "none", "gtree.device.seed": "moved" });
  eq("钥匙串里有了", obj(kc), { "gtree.remote": CFG, "gtree.device.seed": "ab".repeat(32) });
  eq("明文里删掉了,别的(终端缓存)不动", obj(plain), { "gtree.tl.x": "终端缓存" });
  eq("再搬一次:什么都没有了", await m.migrateAll(m.SECRET_KEYS, kc, plain), { "gtree.remote": "none", "gtree.device": "none", "gtree.device.seed": "none" });
}
{
  const plain = store({ "gtree.remote": CFG });
  const kc = store({}, { fail: ["set"] });
  eq("钥匙串写不进:没搬成", await m.moveOne("gtree.remote", kc, plain), "failed");
  eq("明文留着(数据不丢)", obj(plain), { "gtree.remote": CFG });
}
{
  const plain = store({ "gtree.remote": CFG });
  const kc = store({}, { lossy: true });
  eq("写进去读回来不一样:没搬成", await m.moveOne("gtree.remote", kc, plain), "failed");
  eq("明文留着", obj(plain), { "gtree.remote": CFG });
}
{
  const plain = store({ "gtree.remote": CFG });
  const kc = store({}, { fail: ["get"] });
  eq("钥匙串读不了:没搬成", await m.moveOne("gtree.remote", kc, plain), "failed");
  eq("明文留着", obj(plain), { "gtree.remote": CFG });
}
{
  const plain = store({ "gtree.remote": "旧的" });
  const kc = store({ "gtree.remote": CFG });
  eq("钥匙串里已经有(上次搬完没删成 / 之后又写过):以钥匙串为准", await m.moveOne("gtree.remote", kc, plain), "already");
  eq("明文那份删掉、钥匙串的不动", [obj(plain), obj(kc)], [{}, { "gtree.remote": CFG }]);
}
{
  const plain = store({ "gtree.remote": CFG }, { fail: ["remove"] });
  const kc = store();
  eq("搬完明文删不掉:也算搬好了(钥匙串优先,下次再删)", await m.moveOne("gtree.remote", kc, plain), "moved");
  eq("两边都有", [obj(plain), obj(kc)], [{ "gtree.remote": CFG }, { "gtree.remote": CFG }]);
}
{
  const plain = store({ "gtree.remote": CFG });
  eq("没有钥匙串(网页版):不搬", await m.migrateAll(m.SECRET_KEYS, undefined, plain), {});
  eq("明文不动", obj(plain), { "gtree.remote": CFG });
}

// ── 合起来的存储
{
  const plain = store();
  eq("没有钥匙串:就是明文本身", m.secureStore(undefined, plain) === plain, true);
}
{
  const plain = store({ "gtree.remote": CFG });
  const kc = store();
  const s = m.secureStore(kc, plain);
  eq("读:钥匙串没有、明文有 → 给明文的并顺手搬", await s.get("gtree.remote"), CFG);
  eq("搬过去了", [obj(plain), obj(kc)], [{}, { "gtree.remote": CFG }]);
  eq("读:没有的给 null", await s.get("gtree.device"), null);
  await s.set("gtree.device.seed", "seed");
  eq("写:进钥匙串,明文里没有", [obj(plain), obj(kc)["gtree.device.seed"]], [{}, "seed"]);
  await s.remove("gtree.remote");
  eq("删:两边都删", [obj(plain), "gtree.remote" in obj(kc)], [{}, false]);
}
{
  const plain = store({ "gtree.remote": CFG });
  const kc = store({ "gtree.remote": "钥匙串里的" }, { fail: ["get"] });
  const s = m.secureStore(kc, plain);
  eq("读:钥匙串这会儿读不了 → 用明文的(不当成没有)", await s.get("gtree.remote"), CFG);
}
{
  const plain = store();
  const kc = store({ "gtree.remote": "旧值" }, { fail: ["set"] });
  const s = m.secureStore(kc, plain);
  await s.set("gtree.remote", CFG);
  eq("写:钥匙串写不进 → 退回明文,钥匙串里的旧值删掉(免得读到旧的)", [obj(plain), obj(kc)], [{ "gtree.remote": CFG }, {}]);
  eq("之后读到的是新值", await s.get("gtree.remote"), CFG);
}
{
  const plain = store({ "gtree.remote": "旧的明文" });
  const kc = store();
  const s = m.secureStore(kc, plain);
  await s.set("gtree.remote", CFG);
  eq("写:成功后明文里的旧副本删掉", [obj(plain), obj(kc)], [{}, { "gtree.remote": CFG }]);
}
{
  const plain = store({ "gtree.remote": CFG }, { fail: ["remove"] });
  const kc = store({ "gtree.remote": CFG });
  const s = m.secureStore(kc, plain);
  let threw = false;
  try {
    await s.remove("gtree.remote");
  } catch {
    threw = true;
  }
  eq("删:明文删不掉要报出来(断开这台电脑时别以为删干净了),钥匙串那份照删", [threw, obj(kc)], [true, {}]);
}

if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
