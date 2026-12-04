// 把 ../noble.entry.js.txt 用到的 noble 函数打成一个模块,写进 ../noble.gen.ts。
// 2026-11-07 安全审查实测:按这里锁定的版本重新打出来,和仓库里的 noble.gen.ts 逐字节一致(--check 可随时再核对)。
//   cd mobile/prototype/remote/vendor/noble-build && npm ci --ignore-scripts && node build.mjs --check
import { build } from "esbuild";
import { readFileSync, writeFileSync } from "node:fs";

const here = new URL(".", import.meta.url).pathname;
const r = await build({
  stdin: { contents: readFileSync(`${here}../noble.entry.js.txt`, "utf8"), resolveDir: here, loader: "js" },
  bundle: true,
  minify: true,
  format: "esm",
  target: "es2020",
  legalComments: "eof",
  write: false,
});
const v = (p) => JSON.parse(readFileSync(`${here}node_modules/@noble/${p}/package.json`, "utf8")).version;
const out =
  `// @ts-nocheck\n` +
  `// 生成的文件,别手改:@noble/curves ${v("curves")} · @noble/hashes ${v("hashes")} · @noble/ciphers ${v("ciphers")}(MIT,纯 JS),由 esbuild 打成一个模块。\n` +
  r.outputFiles[0].text;
const target = `${here}../noble.gen.ts`;
if (process.argv.includes("--check")) {
  const same = readFileSync(target, "utf8") === out;
  console.log(same ? "noble.gen.ts 与锁定版本重新打包的结果一致" : "noble.gen.ts 和锁定版本打出来的不一样!");
  process.exit(same ? 0 : 1);
}
writeFileSync(target, out);
console.log(`noble.gen.ts ${(out.length / 1024).toFixed(1)} KB`);
