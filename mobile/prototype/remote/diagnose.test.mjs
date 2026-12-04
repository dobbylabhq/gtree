// 连不上时的原因判断:`node remote/diagnose.test.mjs`(在 mobile/prototype 下;用 term-web/node_modules 里的 esbuild)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-diagnose-test-${process.pid}.mjs`;
await build({ entryPoints: [`${here}diagnose.ts`], bundle: true, format: "esm", platform: "node", outfile: out, logLevel: "error" });
const d = await import(pathToFileURL(out).href);
let fails = 0;
const eq = (name, got, want) => {
  if (got !== want) {
    fails++;
    console.log("FAIL", name, "got", got, "want", want);
  } else console.log("ok  ", name);
};
const lan = { online: true, relay: false, host: "192.168.1.5" };
const relay = { online: true, relay: true, host: "relay.dobbylab.com" };
eq("手机没网", d.reasonOf({ ...lan, online: false }), "phone_offline");
eq("局域网够不到", d.reasonOf(lan), "computer_unreachable");
eq("Tailscale 够不到", d.reasonOf({ ...lan, host: "100.73.192.8" }), "tailscale_unreachable");
eq("100.1 不是 Tailscale", d.reasonOf({ ...lan, host: "100.1.2.3" }), "computer_unreachable");
eq("局域网探得到", d.reasonOf({ ...lan, status: 200 }), "computer_up");
eq("中继连不上", d.reasonOf(relay), "relay_unreachable");
eq("电脑没连中继", d.reasonOf({ ...relay, status: 502, relayOffline: true }), "computer_offline");
eq("电脑没及时回应", d.reasonOf({ ...relay, status: 504 }), "computer_slow");
eq("经中继探得到", d.reasonOf({ ...relay, status: 200 }), "computer_up");
// 文案在 i18n/remote.ts(三语都要有每一种原因)
const tout = `${tmpdir()}/gtree-diagnose-text-${process.pid}.mjs`;
await build({ entryPoints: [`${here}../i18n/remote.ts`], bundle: true, format: "esm", platform: "node", outfile: tout, logLevel: "error" });
const text = await import(pathToFileURL(tout).href);
for (const r of ["phone_offline", "computer_unreachable", "tailscale_unreachable", "relay_unreachable", "computer_offline", "computer_slow", "computer_up"]) {
  eq(`列表里有 ${r}`, d.REASONS.includes(r), true);
  for (const l of ["en", "ja", "zh"]) eq(`文案 ${l} ${r}`, typeof text[l].reasons[r] === "string" && text[l].reasons[r].length > 0, true);
}
if (fails) {
  console.log(`${fails} failed`);
  process.exit(1);
}
console.log("all ok");
