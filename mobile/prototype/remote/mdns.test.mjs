// 局域网自动发现(iOS App 阶段 2,remote/mdns.ts):标记和电脑对拍、发现结果怎么并进路线、什么时候浏览、通道里用上发现的地址。
// `node remote/mdns.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";
import { readFileSync } from "node:fs";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-mdns-test-${process.pid}.mjs`;
await build({
  stdin: { contents: 'export * from "./mdns"; export { E2EChannel } from "./e2e";', resolveDir: here, loader: "ts" },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: out,
  logLevel: "error",
});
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

// ── 标记:和电脑 gtree-remote mdns.rs 逐项一致(向量由 Rust 生成)
const vec = JSON.parse(readFileSync(`${here}mdns-vectors.json`, "utf8"));
eq("向量的 info", vec.info, "gtree-mdns v1");
for (const c of vec.cases) eq(`标记对拍 ${JSON.stringify(c.code).slice(0, 20)}`, m.mdnsMarker(c.code), c.marker);
eq("标记 16 位十六进制、不含连接码", /^[0-9a-f]{16}$/.test(m.mdnsMarker("secret-code")) && !m.mdnsMarker("secret-code").includes("secret"), true);
eq("换连接码标记跟着变", m.mdnsMarker("a") !== m.mdnsMarker("b"), true);

// ── 名字
const MK = m.mdnsMarker("the-code");
eq("名字:一样 / 自动改名", [m.nameMatches(MK, MK), m.nameMatches(`${MK} (2)`, MK), m.nameMatches(`${MK}x`, MK), m.nameMatches(`x${MK}`, MK)], [true, true, false, false]);

// ── 私有地址
eq(
  "私有 IPv4",
  ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.5", "169.254.3.4", "172.32.0.1", "8.8.8.8", "100.73.1.2", "127.0.0.1", "192.168.1.256", "fe80::1", "x"].map(m.isPrivateV4),
  [true, true, true, true, true, false, false, false, false, false, false, false],
);

// ── 发现结果 → 路线
const found = [
  { name: MK, port: 17353, addrs: ["fe80::1", "192.168.1.9", "8.8.8.8", "192.168.1.9"] },
  { name: "someone-else", port: 17353, addrs: ["192.168.1.10"] },
  { name: `${MK} (2)`, port: 17354, addrs: ["10.0.0.4"] },
  { name: MK, port: 0, addrs: ["192.168.1.11"] },
  { name: MK, port: 70000, addrs: ["192.168.1.12"] },
  null,
];
eq(
  "只要名字对得上、端口合法、私有 IPv4;去重",
  m.routesFromFound(found, MK).map((r) => `${r.kind} ${r.base}`),
  ["lan http://192.168.1.9:17353", "lan http://10.0.0.4:17354"],
);
const many = [{ name: MK, port: 1, addrs: ["10.0.0.1", "10.0.0.2", "10.0.0.3", "10.0.0.4", "10.0.0.5", "10.0.0.6"] }];
eq("最多 4 条", m.routesFromFound(many, MK).length, 4);
eq("新的才算", m.newRoutes([{ base: "http://192.168.1.9:17353", kind: "lan" }], m.routesFromFound(found, MK)).map((r) => r.base), ["http://10.0.0.4:17354"]);

// ── 什么时候浏览
const T = 1_000_000;
eq("从没浏览过:都浏览", ["lost", "resume", "relay"].map((r) => m.shouldBrowse(T, 0, r)), [true, true, true]);
eq(
  "节流:连不上 15 秒、回前台 10 秒、走中继 2 分钟",
  [
    m.shouldBrowse(T + 14_999, T, "lost"),
    m.shouldBrowse(T + 15_000, T, "lost"),
    m.shouldBrowse(T + 9_999, T, "resume"),
    m.shouldBrowse(T + 10_000, T, "resume"),
    m.shouldBrowse(T + 119_999, T, "relay"),
    m.shouldBrowse(T + 120_000, T, "relay"),
  ],
  [false, true, false, true, false, true],
);

// ── 通道:发现的地址并进这一轮会试的路,不改存下的;电脑给了路线就清掉
const ch = new m.E2EChannel([{ base: "http://192.168.1.5:17353" }, { base: "https://relay.example/c/TOK" }], "the-code");
eq("发现前", ch.candidateRoutes.map((r) => r.base), ["http://192.168.1.5:17353", "https://relay.example/c/TOK"]);
eq(
  "并进新的,返回新加的",
  ch.addFound([{ base: "http://192.168.1.9:17353", kind: "lan" }, { base: "http://192.168.1.5:17353", kind: "lan" }]).map((r) => r.base),
  ["http://192.168.1.9:17353"],
);
eq("再并同一条:没有新的", ch.addFound([{ base: "http://192.168.1.9:17353", kind: "lan" }]).length, 0);
eq("这一轮会试:局域网在前、中继最后", ch.candidateRoutes.map((r) => r.base), ["http://192.168.1.5:17353", "http://192.168.1.9:17353", "https://relay.example/c/TOK"]);
eq("存下的路线不变(发现的不存)", ch.allRoutes.map((r) => r.base), ["http://192.168.1.5:17353", "https://relay.example/c/TOK"]);
ch.setRoutes([{ base: "http://192.168.1.9:17353" }, { base: "https://relay.example/c/TOK" }]);
eq("电脑给了路线:以它为准,发现的清掉", ch.candidateRoutes.map((r) => r.base), ["http://192.168.1.9:17353", "https://relay.example/c/TOK"]);
ch.close();

if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
