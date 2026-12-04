// 手机网页端到端驱动(无头 Chrome + CDP 按 390×844 模拟手机)。用法: node phone.mjs <url> <out.png> [等待毫秒] [脚本]
const [url, out, waitMs = "6000", script = ""] = process.argv.slice(2);
const fs = await import("node:fs");
const { spawn } = await import("node:child_process");
const os = await import("node:os");
const path = await import("node:path");
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cdp-"));
const port = 9300 + Math.floor(Math.random() * 500);
// PHONE_LOCALE=en-US 等:手机的系统语言(手机网页按它选界面语言)
const LOCALE = process.env.PHONE_LOCALE || process.env.PHONE_LANG || "";
const chrome = spawn("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", ["--headless=new", "--disable-gpu", `--remote-debugging-port=${port}`, `--user-data-dir=${dir}`, ...(LOCALE ? [`--lang=${LOCALE}`] : []), "about:blank"], { stdio: "ignore", env: LOCALE ? { ...process.env, LANG: LOCALE.replace("-", "_") + ".UTF-8" } : process.env });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let ver;
for (let i = 0; i < 50; i++) { try { ver = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json(); break; } catch { await sleep(200); } }
const page = ver.find((t) => t.type === "page");
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0; const pending = new Map();
let chooser = null;
ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.method === "Page.fileChooserOpened") chooser = m.params; if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
const send = (method, params = {}) => new Promise((r) => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 2, mobile: true });
await send("Emulation.setTouchEmulationEnabled", { enabled: true });
if (LOCALE) await send("Emulation.setLocaleOverride", { locale: LOCALE });
// navigator.language(页面认系统语言看的是它)不跟 setLocaleOverride 走,要连 Accept-Language 一起换
if (LOCALE) { const v = await send("Browser.getVersion"); await send("Emulation.setUserAgentOverride", { userAgent: v.result.userAgent, acceptLanguage: LOCALE }); }
await send("Page.enable");
await send("Page.navigate", { url });
await sleep(Number(waitMs));
const rect = async (tid) => {
  const sel = tid.endsWith("*") ? `[data-testid^="${tid.slice(0, -1)}"]` : `[data-testid="${tid}"]`;
  const expr = `JSON.stringify((()=>{const es=[...document.querySelectorAll(${JSON.stringify(sel)})].filter(x=>{const r=x.getBoundingClientRect(); return r.bottom>0&&r.top<innerHeight&&r.width>0;}); const e=es[es.length-1]; if(!e) return null; const b=e.getBoundingClientRect(); return {x:b.x+b.width/2,y:b.y+b.height/2};})())`;
  const r = await send("Runtime.evaluate", { expression: expr, returnByValue: true });
  return JSON.parse(r.result.result.value);
};
const mouse = (type, x, y) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1, pointerType: "mouse" });
if (script.startsWith("[")) {
  for (const a of JSON.parse(script)) {
    const [kind, arg, extra] = a;
    if (kind === "wait") { await sleep(arg); continue; }
    if (kind === "taptext") {
      // 点第一个文字以 arg 开头、看得见的可点元素(列表里按名字点)
      const expr = `JSON.stringify((()=>{const es=[...document.querySelectorAll('[role=button],.nsh-press')].filter(e=>{const r=e.getBoundingClientRect();return r.width>0&&r.bottom>0&&r.top<innerHeight&&(e.innerText||'').includes(${JSON.stringify(arg)});});const e=es[es.length-1];if(!e)return null;const b=e.getBoundingClientRect();return {x:b.x+b.width/2,y:b.y+b.height/2};})())`;
      const r = await send("Runtime.evaluate", { expression: expr, returnByValue: true });
      const q = JSON.parse(r.result.result.value);
      if (!q) { console.log("not found text:", arg); continue; }
      await mouse("mousePressed", q.x, q.y); await sleep(60); await mouse("mouseReleased", q.x, q.y); await sleep(400);
      continue;
    }
    if (kind === "file") {
      // 先拦下文件选择框,点按钮,等它弹出,再把文件塞进去
      await send("Page.setInterceptFileChooserDialog", { enabled: true });
      chooser = null;
    const p = await rect(arg);
      if (p) { await mouse("mousePressed", p.x, p.y); await sleep(60); await mouse("mouseReleased", p.x, p.y); }
      for (let i = 0; i < 30 && !chooser; i++) await sleep(100);
      console.log("chooser:", chooser ? chooser.mode : "none");
      if (chooser) await send("DOM.setFileInputFiles", { files: [extra], backendNodeId: chooser.backendNodeId });
      await sleep(1500);
      continue;
    }
    if (kind === "shot") { const sh = await send("Page.captureScreenshot", { format: "png" }); fs.writeFileSync(arg, Buffer.from(sh.result.data, "base64")); console.log("shot", arg); continue; }
    if (kind === "eval") { const r = await send("Runtime.evaluate", { expression: arg, returnByValue: true, awaitPromise: true }); console.log("eval:", JSON.stringify(r.result?.result?.value)); continue; }
    const p = await rect(arg);
    if (!p) { console.log("not found:", arg); continue; }
    if (kind === "tap") { await mouse("mousePressed", p.x, p.y); await sleep(60); await mouse("mouseReleased", p.x, p.y); }
    if (kind === "long") { await mouse("mousePressed", p.x, p.y); await sleep(Number(extra) || 800); await mouse("mouseReleased", p.x, p.y); }
    if (kind === "type") { await mouse("mousePressed", p.x, p.y); await mouse("mouseReleased", p.x, p.y); await sleep(200); await send("Input.insertText", { text: extra }); }
    await sleep(400);
  }
  await sleep(800);
} else if (script) { const r = await send("Runtime.evaluate", { expression: script, awaitPromise: true }); console.log(JSON.stringify(r.result?.result?.value ?? r.result)); await sleep(1500); }
const shot = await send("Page.captureScreenshot", { format: "png" });
fs.writeFileSync(out, Buffer.from(shot.result.data, "base64"));
ws.close(); chrome.kill();
console.log("saved", out);
process.exit(0);
