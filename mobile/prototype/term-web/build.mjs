// 把终端页(xterm.js + 本页脚本 + 样式)打成一个自带一切的 HTML,写成 ../ui/terminal/page.gen.ts 里的字符串常量。
// 不走 CDN:离线也能开;WebView 用 html 内联加载,onMessage / postMessage 全可用。
//   cd term-web && npm install && npm run build
import { build } from "esbuild";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url).pathname;
const js = await build({
  entryPoints: [`${here}src/page.ts`],
  bundle: true,
  minify: true,
  format: "iife",
  target: ["safari15", "chrome100"],
  write: false,
  legalComments: "none",
});
const script = js.outputFiles[0].text.replace(/<\/script/gi, "<\\/script");
const xtermCss = readFileSync(`${here}node_modules/@xterm/xterm/css/xterm.css`, "utf8");
const font = readFileSync(`${here}fonts/sarasa-mono-sc-subset.woff2`).toString("base64");
const pageCss = readFileSync(`${here}src/page.css`, "utf8").replace("/*FONT_SARASA*/", () => `data:font/woff2;base64,${font}`);
const html = readFileSync(`${here}src/page.html`, "utf8")
  .replace("/*XTERM_CSS*/", () => xtermCss)
  .replace("/*PAGE_CSS*/", () => pageCss)
  .replace("/*PAGE_JS*/", () => script);

mkdirSync(`${here}dist`, { recursive: true });
writeFileSync(`${here}dist/page.html`, html);
const out = `${here}../ui/terminal/page.gen.ts`;
mkdirSync(`${here}../ui/terminal`, { recursive: true });
writeFileSync(
  out,
  `// 生成的文件,别手改:改 term-web/src 后跑 \`cd term-web && npm run build\`。\n` +
    `// 内嵌更纱黑体 Mono SC 子集(SIL OFL 1.1,见 term-web/fonts/)。xterm.js ${JSON.parse(readFileSync(`${here}node_modules/@xterm/xterm/package.json`, "utf8")).version}(MIT)及 fit / webgl / unicode11 插件,已内联。\n` +
    `export const TERMINAL_PAGE_HTML: string = ${JSON.stringify(html)};\n`,
);
console.log(`page.html ${(html.length / 1024).toFixed(1)} KB (js ${(script.length / 1024).toFixed(1)} KB) → ui/terminal/page.gen.ts`);
