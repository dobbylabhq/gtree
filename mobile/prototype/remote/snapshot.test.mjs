// 首屏缓存(remote/snapshot.ts,mobile.md 1c):精简、读写、过期、按电脑分开、清掉。
// `node remote/snapshot.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild,nsh 用桩代替:Storage 是内存里的一张表)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";
import { writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const stub = `${tmpdir()}/gtree-nsh-stub-snap-${process.pid}.mjs`;
writeFileSync(
  stub,
  `export function signal(v){let x=v;const f=()=>x;f.set=(n)=>{x=n};return f}
   export const locale=()=>"zh-CN";
   export const mem=new Map();
   export const Storage={getItem:async(k)=>mem.has(k)?mem.get(k):null,setItem:async(k,v)=>{mem.set(k,v)},removeItem:async(k)=>{mem.delete(k)},keys:async()=>[...mem.keys()]};`,
);
// 一个入口带上 map.ts(读回来走同一个 mapAgents,看「内容没变 = 同一个对象」)和 e2e.ts 的 cacheScopeOf
const entry = `${tmpdir()}/gtree-snap-entry-${process.pid}.ts`;
writeFileSync(
  entry,
  `export * from ${JSON.stringify(`${here}snapshot.ts`)};
   export { mapAgents, mapDelegates } from ${JSON.stringify(`${here}map.ts`)};
   export { cacheScopeOf } from ${JSON.stringify(`${here}e2e.ts`)};
   export { mem } from ${JSON.stringify(stub)};`,
);
const out = `${tmpdir()}/gtree-snap-test-${process.pid}.mjs`;
await build({ entryPoints: [entry], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error", alias: { nsh: stub } });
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

const fp = { question: "q", detail: "d", options: "o" };
const data = (extra = {}) => ({
  projects: [
    {
      name: "gtree",
      root: "/r",
      worktrees: [
        {
          name: "fix-login",
          branch: "fix/login",
          path: "/r/fix-login",
          main: false,
          active_at: 100,
          agents: [
            {
              id: "s1",
              tab: "t1",
              agent: "claude",
              phase: "waiting",
              detail: "在等你",
              prompt: "很长的提问".repeat(50),
              updated_at: 1000,
              waiting: { kind: "permission", question: "Do you want to proceed?", detail: ["Bash command", "cargo test"], options: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }], fp },
            },
            { id: "s2", tab: "t2", agent: "codex", phase: "working", detail: "x".repeat(5000), updated_at: 1000 },
          ],
        },
        { name: "gtree", branch: "main", path: "/r", main: true, active_at: 0, agents: [] },
      ],
    },
  ],
  delegates: [{ id: "c1", kind: "open", from: "a / b", to: "gtree / fix-login", program: "Claude Code", body: "做点事", verified: true, since: 900, line: "电脑那句" }],
  starters: [{ id: "claude", name: "Claude Code" }],
  ...extra,
});

// ── 精简:留画首屏要的,丢 prompt、截长字符串 ──
{
  const s = m.slimAgents(data());
  const a = s.projects[0].worktrees[0].agents;
  eq("精简 丢掉 prompt", a[0].prompt, undefined);
  eq("精简 留着 waiting / fp", [a[0].waiting.kind, a[0].waiting.fp], ["permission", fp]);
  eq("精简 长 detail 截到 300", a[1].detail.length, 300);
  eq("精简 空闲线留着(新任务选线)", s.projects[0].worktrees.length, 2);
  eq("精简 委派卡留着、去掉 line", [s.delegates[0].id, s.delegates[0].line], ["c1", undefined]);
  eq("精简 starters 原样", s.starters, [{ id: "claude", name: "Claude Code" }]);
  eq("精简 去空闲线那一档", m.slimAgents(data(), false).projects[0].worktrees.length, 1);
  const noStarters = data();
  delete noStarters.starters;
  eq("精简 老电脑没 starters 就别补(=不显示新任务)", "starters" in m.slimAgents(noStarters), false);
}

// ── 编码 / 解码 / 过期 ──
{
  const now = 1_700_000_000_000;
  const raw = m.encodeSnapshot(data(), now);
  eq("编码 能放下", typeof raw, "string");
  const back = m.decodeSnapshot(raw, now + 60_000);
  eq("解码 时刻", back.at, now);
  eq("解码 内容等于精简后的", back.data, m.slimAgents(data()));
  eq("过期 7 天以上不用", m.decodeSnapshot(raw, now + m.MAX_AGE_MS + 1), undefined);
  eq("将来的时刻(手机改过时间)不用", m.decodeSnapshot(raw, now - 3600_000), undefined);
  eq("坏的 JSON", m.decodeSnapshot("{oops", now), undefined);
  eq("别的版本", m.decodeSnapshot(JSON.stringify({ v: 999, at: now, data: {} }), now), undefined);
  eq("空", m.decodeSnapshot(null, now), undefined);
  // 太大:先丢空闲线,还放不下就不存
  const many = data();
  for (let i = 0; i < 3000; i++) many.projects[0].worktrees.push({ name: `w${i}`, branch: "b".repeat(40), path: `/r/${"p".repeat(40)}${i}`, agents: [] });
  const big = m.encodeSnapshot(many, now);
  eq("线太多 最多留 300 条", big && JSON.parse(big).data.projects[0].worktrees.length, 300);
  const wide = data();
  for (let i = 0; i < 300; i++) wide.projects[0].worktrees.push({ name: `w${i}`, branch: "b", path: `/r/${"p".repeat(1000)}${i}`, agents: [] });
  const w = m.encodeSnapshot(wide, now);
  eq("太大 先丢空闲线(有 agent 的线留着)", w && JSON.parse(w).data.projects[0].worktrees.map((x) => x.name), ["fix-login"]);
  const huge = data();
  huge.delegates = Array.from({ length: 80 }, (_, i) => ({ id: `d${i}`, body: "长".repeat(4000) }));
  eq("太大 还放不下就不存", m.encodeSnapshot(huge, now), undefined);
}

// ── 超过 24 小时的「等你」不画 ──
{
  const now = 1_700_000_000_000;
  const snap = { at: now - 25 * 3600_000, data: m.slimAgents(data()) };
  const v = m.viewOf(snap, now);
  eq("旧缓存 委派卡去掉", v.delegates, []);
  const agents = m.mapAgents(v);
  eq("旧缓存 在等的按空闲画", agents.map((a) => [a.id, a.status, !!a.ask]), [["s1", "idle", false], ["s2", "working", false]]);
  const fresh = m.viewOf({ at: now - 3600_000, data: m.slimAgents(data()) }, now);
  eq("一小时前的 卡片照画", m.mapAgents(fresh).map((a) => [a.id, a.status]), [["s1", "waiting"], ["s2", "working"]]);
  // 被迫停下要你处理的也算「等你」
  const stopped = data();
  stopped.projects[0].worktrees[0].agents[1] = { id: "s2", tab: "t2", phase: "error", stop: { kind: "auth_expired", at: 1, urgent: true } };
  eq("旧缓存 被迫停下的不进等你", m.mapAgents(m.dropAsks(stopped)).map((a) => a.status), ["idle", "idle"]);
}

// ── 读回来走同一个 mapAgents:连上后内容没变的是同一个对象(卡片不闪)──
{
  const now = Date.now();
  const raw = m.encodeSnapshot(data(), now);
  const cached = m.mapAgents(m.decodeSnapshot(raw, now).data);
  const live = m.mapAgents(data());
  eq("缓存和电脑给的同一份内容 → 同一个对象", cached[0] === live[0] && cached[1] !== undefined, true);
  eq("program 带上(决定进对话页还是终端)", live.map((a) => a.program), ["claude", "codex"]);
}

// ── Storage:按电脑分开、合并写、清掉 ──
{
  m.mem.clear();
  const A = m.cacheScopeOf("code-a");
  const B = m.cacheScopeOf("code-b");
  eq("两台电脑标记不同", A !== B, true);
  m.saveSnapshot(A, data());
  m.saveSnapshot(A, data({ starters: [{ id: "codex", name: "Codex" }] }));
  eq("合并写:没到点不写", m.mem.size, 0);
  await m.flushSnapshot();
  eq("flush 只写最后一份", (await m.loadSnapshot(A)).data.starters, [{ id: "codex", name: "Codex" }]);
  m.saveSnapshot(B, data());
  await m.flushSnapshot();
  eq("B 读不到 A 的", (await m.loadSnapshot(B)).data.starters, [{ id: "claude", name: "Claude Code" }]);
  eq("没存过的电脑", await m.loadSnapshot(m.cacheScopeOf("code-c")), undefined);
  // 只留当前这台
  m.mem.set("gtree.tl.idx", "[]");
  await m.clearOtherSnapshots(B);
  eq("只留当前这台(别的键不碰)", [...m.mem.keys()].sort(), ["gtree.tl.idx", `gtree.snap.${B}`].sort());
  // 被拒 / 连接码作废:清掉这台
  m.saveSnapshot(B, data());
  await m.clearSnapshot(B);
  await m.flushSnapshot();
  eq("清掉后排着的那次也不写", m.mem.has(`gtree.snap.${B}`), false);
  // 过期的读的时候顺手删掉
  m.mem.set(`gtree.snap.${A}`, JSON.stringify({ v: 1, at: Date.now() - m.MAX_AGE_MS - 1000, data: {} }));
  eq("过期 读不到", await m.loadSnapshot(A), undefined);
  eq("过期 顺手删掉", m.mem.has(`gtree.snap.${A}`), false);
}

console.log(fails ? `${fails} FAILED` : "all ok");
process.exit(fails ? 1 : 0);
