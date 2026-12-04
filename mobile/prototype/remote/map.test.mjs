// 「等你」卡片的选项来自电脑认出的终端画面:`node remote/map.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild,nsh 用桩代替、语言按中文)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";
import { writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-map-test-${process.pid}.mjs`;
// map.ts 经 i18n 引 nsh:换成桩,界面语言固定中文(下面的断言按中文写)
const stub = `${tmpdir()}/gtree-nsh-stub-map-${process.pid}.mjs`;
writeFileSync(
  stub,
  `export function signal(v){let x=v;const f=()=>x;f.set=(n)=>{x=n};return f}
   export const locale=()=>"zh-CN";
   export const Storage={getItem:async()=>null,setItem:async()=>{},removeItem:async()=>{}};`,
);
await build({ entryPoints: [`${here}map.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error", alias: { nsh: stub } });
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
const fp = { question: "aa", detail: "bb", options: "cc" };
const one = (waiting, id = "s1") => m.mapAgents({ projects: [{ name: "p", worktrees: [{ name: "w", agents: [{ id, tab: "t1", phase: "waiting", waiting }] }] }] })[0];

// Claude Code 2.x 的 Bash 授权:4 个选项,No 是 4
{
  const a = one({
    kind: "permission",
    text: "要执行命令",
    question: "Do you want to proceed?",
    detail: ["Bash command", "删除临时构建输出目录", "ls build_tmp"],
    options: [
      { key: "1", label: "Yes", selected: true },
      { key: "2", label: "Yes, and always allow access to /repo from this project" },
      { key: "3", label: "Yes, and switch to auto mode · auto mode handles these prompts for you" },
      { key: "4", label: "No" },
    ],
    fp,
  });
  eq("标题按工具名", a.ask.title, "要执行命令");
  eq("正文去掉工具名那行", a.ask.detail, "删除临时构建输出目录\nls build_tmp");
  eq("按真实编号", a.ask.options.map((o) => [o.id, o.key]), [["allow", "1"], ["always", "2"], ["deny", "4"]]);
  eq("以后这类都允许写清范围", a.ask.options[1].hint, "Yes, and always allow access to /repo from this project");
  eq("指纹原样带着", a.ask.fp, fp);
}
// 有风险的命令:不给「以后这类都允许」
{
  const a = one({ kind: "permission", detail: ["Bash command", "rm -rf build"], options: [{ key: "1", label: "Yes" }, { key: "2", label: "Yes, and don't ask again for rm commands" }, { key: "3", label: "No" }], fp }, "s2");
  eq("有风险", a.ask.risk, "high");
  eq("有风险时没有 always", a.ask.options.map((o) => o.id), ["allow", "deny"]);
}
// 电脑没认出画面(没有指纹):不猜,一个按钮都不给
{
  const a = one({ kind: "permission", text: "要执行命令" }, "s3");
  eq("认不出就没有选项", a.ask.options, []);
  const b = one({ kind: "permission", text: "x", options: [{ key: "1", label: "Yes" }] }, "s4");
  eq("没指纹也不给", b.ask.options, []);
}
// 没有 No 那一项:拒绝按 esc
{
  const a = one({ kind: "permission", detail: ["Create file", "a.txt"], options: [{ key: "1", label: "Yes" }, { key: "2", label: "Yes, allow all edits" }], fp }, "s5");
  eq("改文件的标题", a.ask.title, "要修改文件");
  eq("拒绝按 esc", a.ask.options.map((o) => [o.id, o.key]), [["allow", "1"], ["deny", "esc"]]);
}
// 提问:原样
{
  const a = one({ kind: "question", question: "Which one?", detail: ["Pick a color"], options: [{ key: "1", label: "Red" }, { key: "2", label: "Blue" }], fp }, "s6");
  eq("提问原样", a.ask.options.map((o) => [o.key, o.label]), [["1", "Red"], ["2", "Blue"]]);
  eq("提问正文", a.ask.detail, "Pick a color\nWhich one?");
}
// 命令被截掉开头
{
  const a = one({ kind: "permission", detail: ["│ line 59", "│ EOF"], truncated: true, options: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }], fp }, "s7");
  eq("截断标记", a.ask.truncated, true);
  eq("截断时整段都是命令", a.ask.detail, "│ line 59\n│ EOF");
}
// 指纹变了:卡片签名跟着变(手机换一张新卡)
{
  const w = { kind: "permission", detail: ["Bash command", "ls"], options: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] };
  const s1 = one({ ...w, fp }, "s8").ask.sig;
  const s2 = one({ ...w, fp: { ...fp, detail: "dd" } }, "s8").ask.sig;
  eq("指纹变了签名变", s1 !== s2, true);
}
// 委派卡片:进「等你」队列(id 带 d:),只有「拒绝 / 批准」两项,没有「总是允许」;认不出来源的标高风险(按住才批准)
{
  const ds = m.mapDelegates({
    projects: [],
    delegates: [
      { id: "abc", kind: "open", from: "gtree / main", to: "web / fix", program: "Claude Code", body: "修登录", opens_tab: true, verified: true, since: 5 },
      { id: "def", kind: "send", from: "", to: "web / fix", program: "Codex", body: "再跑一次", verified: false },
      { kind: "open" },
      { id: "ghi", kind: "weird" },
    ],
  });
  eq("委派:没 id 的丢掉", ds.map((a) => a.id), ["d:abc", "d:def", "d:ghi"]);
  eq("委派:目标拆成项目 / worktree", [ds[0].project, ds[0].worktree, ds[0].status], ["web", "fix", "waiting"]);
  eq("委派:按钮", ds[0].ask.options.map((o) => [o.id, o.key, o.label]), [["allow", "approve", "批准并开始"], ["deny", "deny", "拒绝"]]);
  eq("委派:没有总是允许", ds.every((a) => !a.ask.options.some((o) => o.id === "always")), true);
  eq("委派:标题", ds[0].ask.title, "要在 web / fix 开 Claude Code 干活");
  eq("委派:认得出 = 低风险", [ds[0].ask.risk, ds[1].ask.risk, !!ds[1].ask.consequence], ["low", "high", true]);
  eq("委派:未知种类当纯确认", [ds[2].ask.delegate.kind, ds[2].ask.title], ["approve", "要你确认一件事"]);
  eq("委派:开始等的时刻", ds[0].ask.since, 5);
  eq("委派:内容没变沿用同一个对象", m.mapDelegates({ delegates: [{ id: "abc", kind: "open", from: "gtree / main", to: "web / fix", program: "Claude Code", body: "修登录", opens_tab: true, verified: true, since: 5 }] })[0] === ds[0], true);
  eq("委派:mapAgents 不收委派", m.mapAgents({ projects: [], delegates: [{ id: "x" }] }).length, 0);
  eq("委派 id 前缀", [m.isDelegateId("d:abc"), m.isDelegateId("s1")], [true, false]);
}
// agent 被迫停下:要你处理的(红)成一张「去终端里处理」的卡;断网 / 额度没到点的(琥珀)不进「等你」,只在「全部」里写原因
{
  const stopped = (stop) => m.mapAgents({ projects: [{ name: "p", worktrees: [{ name: "w", agents: [{ id: "s9", tab: "t9", phase: "error", stop }] }] }] })[0];
  const auth = stopped({ kind: "auth_expired", at: 100, urgent: true });
  eq("登录过期 进等你", [auth.status, auth.ask.title, auth.ask.detail, auth.ask.options.length], ["waiting", "登录过期了", "在这个终端里输入 /login", 0]);
  const net = stopped({ kind: "network", at: 100, urgent: false });
  eq("断网 不进等你", [net.status, net.ask, net.doing], ["idle", undefined, "网断了,停在半路"]);
  const soon = Math.floor(Date.now() / 1000) + 600;
  const usage = stopped({ kind: "usage_limit", resets_at: soon, at: 100, urgent: false });
  eq("额度没到点 带恢复时间", [usage.status, usage.doing.startsWith("额度用完 · "), usage.doing.includes("恢复")], ["idle", true, true]);
  eq("限流和别的错误同一句", m.stopText({ kind: "rate_limited" }, 0), m.stopText({ kind: "other" }, 0));
}

if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
