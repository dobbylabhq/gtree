// 认出地址是哪条路(局域网 / Tailscale / 中继):`node remote/route.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-route-test-${process.pid}.mjs`;
await build({ entryPoints: [`${here}route.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error" });
const r = await import(pathToFileURL(out).href);
let fails = 0;
const eq = (name, got, want) => {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) {
    fails++;
    console.log("FAIL", name, "got", g, "want", w);
  } else console.log("ok  ", name);
};
const lan = "http://192.168.1.5:7788";
const ts = "http://100.73.192.8:7788";
const relay = "https://relay.dobbylab.com/c/TOK";
eq("分类", [lan, ts, relay, "http://10.0.0.2:1", "http://mac.tail1234.ts.net:7788"].map(r.kindOf), ["lan", "tailscale", "relay", "lan", "tailscale"]);
eq("100.128 不是 Tailscale", r.kindOf("http://100.128.0.1:1"), "lan");
eq("中继地址", [r.isRelayBase(relay), r.isRelayBase(lan), r.isRelayBase("notaurl")], [true, false, false]);

// ── 选路(iOS App 阶段 1)
const plan = (routes, o) => r.planAttempts(routes.map((base) => ({ base })), o).map((a) => `${a.route.kind}@${a.delay}`);
eq("直连立刻一起发,中继晚 400ms", plan([relay, lan, ts]), ["lan@0", "tailscale@0", "relay@400"]);
eq("只有中继:立刻发", plan([relay]), ["relay@0"]);
eq("https 页面:http 的路不试,中继立刻发", plan([lan, relay], { secureOnly: true }), ["relay@0"]);
eq("后台探直连:不试中继", plan([lan, relay], { directOnly: true }), ["lan@0"]);
eq("去重、去掉不像地址的、末尾斜杠", r.normalizeRoutes([{ base: lan + "/" }, { base: lan }, { base: "javascript:alert(1)" }, { base: 3 }, {}]).map((x) => x.base), [lan]);
eq("种类以地址为准", r.normalizeRoutes([{ base: relay, kind: "lan" }])[0].kind, "relay");
eq(
  "都不通时报哪个:版本 > 连接码 > 不是那台电脑 > 够不到",
  [
    r.pickFailure([{ status: 0 }, { status: 401 }, { status: 426 }]).status,
    r.pickFailure([{ status: 0 }, { status: 0, code: "host_mismatch" }, { status: 401 }]).status,
    r.pickFailure([{ status: 0 }, { status: 0, code: "host_mismatch" }]).code,
    r.pickFailure([]).status,
  ],
  [426, 401, "host_mismatch", 0],
);
const R = [lan, relay].map((base) => ({ base, kind: r.kindOf(base) }));
eq("走中继、有直连:要探", r.shouldProbe("relay", R, false), true);
eq("走直连:不探", r.shouldProbe("lan", R, false), false);
eq("https 页面里直连用不了:不探", r.shouldProbe("relay", R, true), false);
eq("只有中继:不探", r.shouldProbe("relay", [R[1]], false), false);
eq("电脑给了新路线就用电脑的", r.mergeRoutes(R, [{ base: "http://192.168.1.9:7788" }]).map((x) => x.base), ["http://192.168.1.9:7788"]);
eq("电脑没给(老电脑):留着原来的", r.mergeRoutes(R, undefined).map((x) => x.kind), ["lan", "relay"]);
eq("回到前台", [r.resumeAction(0), r.resumeAction(19_999), r.resumeAction(20_000), r.resumeAction(3_600_000)], ["probe", "probe", "fresh", "fresh"]);
if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
