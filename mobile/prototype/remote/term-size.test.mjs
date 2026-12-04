// 终端尺寸归谁的手机这头(remote/term.ts):默认不报尺寸;「用手机尺寸」开着才报;关掉 / 锁屏 / 切后台 / 断开 / 离开都还给电脑。
// `node remote/term-size.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild,nsh 用桩代替)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";
import { writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const stub = `${tmpdir()}/gtree-nsh-stub-${process.pid}.mjs`;
writeFileSync(
  stub,
  `export function signal(v){let x=v;const f=()=>x;f.set=(n)=>{x=n};return f}
   export const Storage={getItem:async()=>null,setItem:async()=>{},removeItem:async()=>{}};
   export const locale=()=>"en-US";`,
);
const out = `${tmpdir()}/gtree-term-size-test-${process.pid}.mjs`;
await build({ entryPoints: [`${here}term.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error", alias: { nsh: stub } });
const { RemoteTerm } = await import(pathToFileURL(out).href);

let fails = 0;
const eq = (name, got, want) => {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) {
    fails++;
    console.log("FAIL", name, "got", g, "want", w);
  } else console.log("ok  ", name);
};

const sent = [];
let ws;
const chan = {
  cacheScope: "t",
  onUp: () => () => {},
  openSocket() {
    ws = { readyState: 1, send: (s) => sent.push(JSON.parse(s)), close() {} };
    return ws;
  },
};
const t = new RemoteTerm(chan, "tab1");
const toPage = [];
t.timeline.listen((m) => toPage.push(m.t));
ws.onopen();
const take = () => sent.splice(0).map((m) => (m.t === "resize" ? `resize ${m.cols}x${m.rows}` : m.t));

eq("打开终端页:不报尺寸(默认按电脑的尺寸看)", take(), []);
t.pause();
eq("没用手机尺寸时切后台:什么都不发", take(), []);
t.resize(44, 30);
eq("打开「用手机尺寸」:报手机尺寸", take(), ["resize 44x30"]);
t.resize(44, 20);
eq("开着时键盘弹出:跟着报", take(), ["resize 44x20"]);
t.release();
eq("关掉开关:还给电脑", take(), ["release"]);
t.release();
eq("重复关不重复发", take(), []);
t.resize(44, 30);
take();
t.pause();
eq("用着手机尺寸时切后台:还给电脑", take(), ["release"]);
eq("页面上的开关跟着关", toPage.splice(0), ["tl-own-off", "tl-own-off"]);
t.reconnectNow();
eq("回前台:不自动要回", take(), []);
t.resize(44, 30);
take();
ws.onopen();
eq("断线重连:不自动再要(电脑断开时已收回)", take(), []);
eq("重连时页面开关也关", toPage.splice(0), ["tl-own-off"]);
t.dispose();
eq("重连后离开终端页:没占着就不用放手", take(), []);
const t2 = new RemoteTerm(chan, "tab2");
ws.onopen();
t2.resize(50, 30);
take();
t2.dispose();
eq("用着手机尺寸时离开终端页:放手", take(), ["release"]);

if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
