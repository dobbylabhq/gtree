// 连接码在地址栏里留不留(iPhone 添加到主屏幕):`node remote/link.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-link-test-${process.pid}.mjs`;
await build({ entryPoints: [`${here}link.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error" });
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
const L = (ios, standalone) => ({ origin: "http://192.168.1.5:7788", hash: "#k=CODE", ios, standalone });
eq("iPhone Safari(非 standalone):留着", m.keepLinkInAddress(L(true, false)), true);
eq("iPhone 主屏幕(standalone):抹掉", m.keepLinkInAddress(L(true, true)), false);
eq("安卓 / 电脑浏览器:抹掉", m.keepLinkInAddress(L(false, false)), false);
eq("老 host.js(不给 ios):抹掉", m.keepLinkInAddress({ origin: "x", hash: "#k=C" }), false);
eq("没有宿主(App):抹掉", m.keepLinkInAddress(null), false);
eq("只留连接参数", m.linkHash("#open=a1&tab=t9&k=CODE"), "#k=CODE");
eq("静态站的 r / t 一起留", m.linkHash("#r=https%3A%2F%2Fr.example.com&t=TOK&k=CODE&a=x"), "#r=https%3A%2F%2Fr.example.com&t=TOK&k=CODE");
eq("没有连接码:空", m.linkHash("#open=a1&tab=t9"), "");
eq("写回:记下的优先", m.addressHash({ base: "https://r.example.com/c/TOK", key: "CODE", link: "#r=x&t=TOK&k=CODE" }, "https://m.dobbylab.com"), "#r=x&t=TOK&k=CODE");
eq("写回:老配置同源只靠 k", m.addressHash({ base: "http://192.168.1.5:7788", key: "C+D" }, "http://192.168.1.5:7788/"), "#k=C%2BD");
eq("写回:老配置不同源不写", m.addressHash({ base: "https://r.example.com/c/TOK", key: "CODE" }, "https://m.dobbylab.com"), "");

// ── 配对链接 v2(2026-12):App 链接 / 网页链接带上所有路线和电脑指纹;老链接照样认
const CODE = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TOK = "F5l4Cma3HT1knnN3mkXLnrn-ag63PNip";
eq("路由令牌和电脑 tunnel::route_token 一致", m.routeToken(CODE), TOK);
const FP = "00112233445566778899aabbccddeeff";
const pick = (p) => p && { key: p.key, base: p.base, relay: p.relay ?? false, fp: p.fp ?? null, routes: p.routes.map((r) => `${r.kind} ${r.base}`) };
eq(
  "App 链接 v2:所有路线 + 指纹,中继由连接码算出路径",
  pick(m.parsePairLink(`gtree://pair?k=${CODE}&v=2&h=${FP}&lan=192.168.1.5:17353&ts=100.101.2.3:17353&relay=relay.dobbylab.com`)),
  {
    key: CODE,
    base: `https://relay.dobbylab.com/c/${TOK}`,
    relay: true,
    fp: FP,
    routes: ["lan http://192.168.1.5:17353", "tailscale http://100.101.2.3:17353", `relay https://relay.dobbylab.com/c/${TOK}`],
  },
);
eq(
  "App 链接:自建的 http 中继(完整地址、编码过)",
  pick(m.parsePairLink(`gtree://pair?k=${CODE}&v=2&h=${FP}&relay=http:%2F%2F10.0.0.2:8787`))?.routes,
  [`relay http://10.0.0.2:8787/c/${TOK}`],
);
eq(
  "网页链接 v2(中继托管页 + 井号后路线):去重,中继只留一条",
  pick(m.parsePairLink(`https://relay.dobbylab.com/?r=${TOK}#k=${CODE}&v=2&h=${FP}&lan=192.168.1.5:17353&relay=relay.dobbylab.com`)),
  { key: CODE, base: `https://relay.dobbylab.com/c/${TOK}`, relay: true, fp: FP, routes: ["lan http://192.168.1.5:17353", `relay https://relay.dobbylab.com/c/${TOK}`] },
);
eq(
  "老链接:局域网页面 #k=",
  pick(m.parsePairLink(`http://192.168.1.5:17353/#k=${CODE}`)),
  { key: CODE, base: "http://192.168.1.5:17353", relay: false, fp: null, routes: ["lan http://192.168.1.5:17353"] },
);
eq("老链接:中继旧格式 /c/<令牌>/", pick(m.parsePairLink(`https://relay.dobbylab.com/c/${TOK}/#k=${CODE}`))?.routes, [`relay https://relay.dobbylab.com/c/${TOK}`]);
eq("老链接:静态站 #r=&t=&k=", pick(m.parsePairLink(`https://m.dobbylab.com/#r=relay.dobbylab.com&t=${TOK}&k=${CODE}`))?.base, `https://relay.dobbylab.com/c/${TOK}`);
eq(
  "可行性验证时的 gtree://pair?l=<网页链接>",
  pick(m.parsePairLink(`gtree://pair?l=${encodeURIComponent(`http://192.168.1.5:17353/#k=${CODE}`)}`))?.base,
  "http://192.168.1.5:17353",
);
eq("不是 v2 时不理 lan= 之类(老链接里没有)", pick(m.parsePairLink(`http://10.0.0.9:1/#k=${CODE}&lan=192.168.1.5:1`))?.routes, ["lan http://10.0.0.9:1"]);
eq("指纹格式不对就当没有", pick(m.parsePairLink(`gtree://pair?k=${CODE}&v=2&h=zz&lan=192.168.1.5:1`))?.fp, null);
eq("地址里塞了怪东西的路线不要", pick(m.parsePairLink(`gtree://pair?k=${CODE}&v=2&lan=evil.com/x&relay=a%20b`)), null);
eq("认不出:null", [m.parsePairLink("hello"), m.parsePairLink("gtree://pair?v=2&lan=1.2.3.4:5")], [null, null]);
eq("网页链接 v2 写回地址栏时连 v2 参数一起留", m.linkHash(`#open=x&k=C&v=2&h=${FP}&lan=1.2.3.4:5&relay=r.example`), `#k=C&v=2&h=${FP}&lan=1.2.3.4:5&relay=r.example`);
// ── Universal Link(阶段 2 备好):https://<网站>/pair#…,参数和 App 链接一样,网站本身不算路线
eq(
  "Universal Link:路线只来自参数",
  pick(m.parsePairLink(`https://dobbylab.com/pair#k=${CODE}&v=2&h=${FP}&lan=192.168.1.5:17353&relay=relay.dobbylab.com`)),
  { key: CODE, base: `https://relay.dobbylab.com/c/${TOK}`, relay: true, fp: FP, routes: ["lan http://192.168.1.5:17353", `relay https://relay.dobbylab.com/c/${TOK}`] },
);
eq("Universal Link:末尾斜杠也认", pick(m.parsePairLink(`https://dobbylab.com/pair/#k=${CODE}&v=2&lan=192.168.1.5:1`))?.routes, ["lan http://192.168.1.5:1"]);
eq("Universal Link:没有路线参数不认(不把网站当电脑)", m.parsePairLink(`https://dobbylab.com/pair#k=${CODE}`), null);
eq("Universal Link:连接码在 ? 里不认(会进服务器日志)", m.parsePairLink(`https://dobbylab.com/pair?k=${CODE}&v=2&lan=192.168.1.5:1`), null);
eq("http 的 /pair 不是 Universal Link,按普通网页链接(页面即电脑)处理", pick(m.parsePairLink(`http://dobbylab.com/pair#k=${CODE}&v=2&lan=192.168.1.5:1`))?.routes, ["lan http://192.168.1.5:1", "lan http://dobbylab.com"]);
if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
