// 手机新开任务的选线规则:`node newtask.test.mjs`(在 mobile/prototype 下)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-newtask-test-${process.pid}.mjs`;
await build({ entryPoints: [`${here}newtask.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error" });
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
const L = (project, name, o = {}) => ({ path: `/r/${project}/${name}`, project, name, branch: o.branch ?? name, main: !!o.main, activeAt: o.at ?? 0, status: o.st ?? "idle" });
const lines = [
  L("gtree", "gtree", { main: true, at: 50 }),
  L("gtree", "fix-a", { at: 300, st: "working" }),
  L("gtree", "fix-b", { at: 200 }),
  L("shop", "shop", { main: true }),
  L("shop", "pay", { at: 400, st: "waiting", branch: "feat/payment" }),
];
const name = (l) => l?.name;

eq("上次用的、现在空着:选它", name(m.pickDefault(lines, "/r/gtree/gtree")), "gtree");
eq("上次用的在干活:不选,改选最近空着的", name(m.pickDefault(lines, "/r/gtree/fix-a")), "fix-b");
eq("上次用的已经没了:最近空着的", name(m.pickDefault(lines, "/r/x/y")), "fix-b");
eq("都没动静:最近项目的主目录", name(m.pickDefault([L("a", "a", { main: true }), L("b", "b", { main: true })])), "a");
eq("都在干活:还是给一条(第一条)", name(m.pickDefault([L("a", "x", { st: "working" })])), "x");
eq("没有线", m.pickDefault([]), undefined);
eq("最近:有动静的按新到旧,最多 5 条", m.recentLines(lines).map(name), ["pay", "fix-a", "fix-b", "gtree"]);
eq("最近最多 5 条", m.recentLines(Array.from({ length: 9 }, (_, i) => L("p", `w${i}`, { at: i + 1 }))).length, 5);
eq("分组:最近有动静的项目在前,组内主目录在前", m.groupLines(lines).map((g) => [g.project, g.lines.map(name)]), [
  ["shop", ["shop", "pay"]],
  ["gtree", ["gtree", "fix-a", "fix-b"]],
]);
eq("搜索:分支也认、不分大小写", m.matchLines(lines, "PAYMENT").map(name), ["pay"]);
eq("搜索:每个词都要中", m.matchLines(lines, "gtree fix").map(name), ["fix-a", "fix-b"]);
eq("搜索:空 = 全部", m.matchLines(lines, "  ").length, 5);
const st = [{ id: "codex" }, { id: "claude" }, { id: "antigravity" }];
eq("agent:上次用的", m.pickStarter(st, "antigravity").id, "antigravity");
eq("agent:上次用的没装了 → Claude Code", m.pickStarter(st, "gone").id, "claude");
eq("agent:没有 Claude Code → 第一个", m.pickStarter([{ id: "codex" }]).id, "codex");
eq("请求 id 每次不同", m.newRid() !== m.newRid() && /^[0-9a-f]{24}$/.test(m.newRid()), true);

if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
