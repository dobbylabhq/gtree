// 几条路一起试 + 电脑签名 + 换路(iOS App 阶段 1,docs/mobile.md 第〇节):`node remote/route-race.test.mjs`(在 mobile/prototype 下)。
// 用假的 WebSocket 扮演电脑:按地址决定这条路的表现(正常握手 / 一直不通 / 立刻断开 / 连接码不对 / 另一台电脑 / 不签名 ...)。
import { pathToFileURL } from "node:url";
import { tmpdir } from "node:os";

const here = new URL(".", import.meta.url).pathname;
const { build } = await import(pathToFileURL(`${here}../term-web/node_modules/esbuild/lib/main.js`).href);
const out = `${tmpdir()}/gtree-race-test-${process.pid}.mjs`;
await build({
  stdin: {
    contents: 'export * from "./e2e"; export { x25519, ed25519 } from "./vendor/noble"; export * from "./route"; export { hostFingerprint } from "./ident";',
    resolveDir: here,
    loader: "ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile: out,
  logLevel: "error",
});
const m = await import(pathToFileURL(out).href);
const CODE = "the-code";
const enc = new TextEncoder();
const cat = (...a) => {
  const o = new Uint8Array(a.reduce((n, x) => n + x.length, 0));
  let i = 0;
  for (const x of a) (o.set(x, i), (i += x.length));
  return o;
};
const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// 这台电脑的固定身份,和另一台电脑
const HOST = new Uint8Array(32).fill(7);
const OTHER = new Uint8Array(32).fill(9);
const FP = m.hostFingerprint(m.ed25519.getPublicKey(HOST));

/** 每个地址(host:port)的行为:kind = ok(ms 后握手)/ hang / close / badkey;
 *  seed = 用哪把电脑钥匙签(默认 HOST;null = 不签,老电脑);badsig = 签名改坏;proto / phoneTooOld / silent 同以前 */
let behave = {};
const opened = [];
const sockets = [];
const wsOf = (host) => sockets.filter((w) => new URL(w.url.replace(/^ws/, "http")).host === host);
class FakeWS {
  constructor(url) {
    this.url = url;
    sockets.push(this);
    this.readyState = 0;
    opened.push(url);
    const host = new URL(url.replace(/^ws/, "http")).host;
    const b = behave[host] ?? { kind: "hang" };
    this.b = b;
    if (b.kind === "hang") return;
    setTimeout(() => {
      if (this.readyState === 3) return;
      if (b.kind === "close") return this._close();
      this.readyState = 1;
      this.onopen?.();
    }, b.ms ?? 5);
  }
  _close() {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.onclose?.();
  }
  close() {
    this._close();
  }
  send(data) {
    const d = new Uint8Array(data);
    if (d[0] === 0x10 && !this.msg4Sent) globalThis.helloEarly = true;
    setTimeout(() => this._serve(d), 1);
  }
  _reply(obj) {
    this.onmessage?.({ data: m.sealFrame(this.keys.s2c, this.sn++, enc.encode(JSON.stringify(obj))).buffer });
  }
  _serve(d) {
    if (this.readyState !== 1) return;
    if (d[0] === 1) {
      this.msg1 = d;
      const sk = m.x25519.utils.randomSecretKey();
      const msg2 = cat(Uint8Array.of(2), m.x25519.getPublicKey(sk), crypto.getRandomValues(new Uint8Array(32)));
      this.msg2 = msg2;
      this.keys = m.deriveKeys(m.x25519.getSharedSecret(sk, d.slice(1, 33)), this.b.kind === "badkey" ? "other" : CODE, d, msg2);
      this.onmessage?.({ data: msg2.buffer });
    } else if (d[0] === 3) {
      const want = cat(Uint8Array.of(3), m.confirmMac(this.keys.conf, "client", this.msg1, this.msg2));
      if (m.toHex(want) !== m.toHex(d)) return this._close();
      this.rn = 0;
      this.sn = 0;
      this.msg4Sent = true;
      this.onmessage?.({ data: cat(Uint8Array.of(4), m.confirmMac(this.keys.conf, "server", this.msg1, this.msg2)).buffer });
    } else if (d[0] === 0x10) {
      const msg = JSON.parse(new TextDecoder().decode(m.openFrame(this.keys.c2s, this.rn++, d)));
      if (msg.t === "hello") {
        globalThis.lastHello = msg;
        if (this.b.silent) return;
        if (this.b.phoneTooOld) return this._reply({ t: "error", error: "phone_too_old" });
        const st = { t: "state", state: "allowed", ...(this.b.proto != null ? { proto: this.b.proto, min: 1 } : {}) };
        const seed = this.b.seed === undefined ? HOST : this.b.seed;
        if (seed) {
          const sig = m.ed25519.sign(cat(enc.encode("gtree-host-sig v1"), this.msg1, this.msg2), seed);
          if (this.b.badsig) sig[3] ^= 1;
          st.host = { key: hex(m.ed25519.getPublicKey(seed)), sig: hex(sig) };
          st.proto = 4;
          st.min = 1;
          st.hello = { name: "MacBook", version: "x", lang: "zh" };
          st.agents = { projects: [] };
          st.asig = "abc";
          if (this.b.routes) st.routes = this.b.routes;
        }
        this._reply(st);
      } else if (msg.t === "wsopen") this._reply({ t: "wsopened", id: msg.id });
      else if (msg.t === "req") {
        if (this.b.deaf) return;
        this._reply({ t: "res", id: msg.id, status: this.b.status ?? 200, headers: {} });
        this._reply({ t: "end", id: msg.id });
      }
    }
  }
}
globalThis.WebSocket = FakeWS;

let fails = 0;
const eq = (name, got, want) => {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) {
    fails++;
    console.log("FAIL", name, "got", g, "want", w);
  } else console.log("ok  ", name);
};
const LAN = "http://192.168.1.5:7788";
const TS = "http://100.73.192.8:7788";
const RELAY = "https://relay.example.com/c/TOK";
const hostOf = (u) => new URL(u.replace(/^ws/, "http")).host;
const H = { lan: hostOf(LAN), ts: hostOf(TS), relay: hostOf(RELAY) };
const ALL = [LAN, TS, RELAY].map((base) => ({ base }));
const run = async (routes, b, opts = {}) => {
  behave = b;
  opened.length = 0;
  const ch = new m.E2EChannel(routes, CODE, "dev", "phone", !!opts.secureOnly, opts.fp);
  const t0 = Date.now();
  try {
    await ch.ensure();
    return { route: ch.active?.kind, ms: Date.now() - t0, opened: opened.map(hostOf), ch };
  } catch (e) {
    return { err: e.status, code: e.code, ms: Date.now() - t0, opened: opened.map(hostOf), ch };
  }
};

// ── 单条路(老配置)照旧
{
  const r = await run(RELAY + "/", { [H.relay]: { kind: "ok" } });
  eq("中继:连上、认出是中继", [r.route, r.ch.routeInfo.base], ["relay", RELAY]);
  r.ch.close();
}
{
  const r = await run(LAN, { [H.lan]: { kind: "badkey" } });
  eq("只有一条路、连接码对不上:401", r.err, 401);
}
{
  const r = await run(LAN, { [H.lan]: { kind: "close" } });
  eq("立刻断开:连不上", [r.err, r.ms < 500], [0, true]);
}
{
  const r = await run(LAN, { [H.lan]: { kind: "ok" } }, { secureOnly: true });
  eq("https 页面连 http 地址:不试", [r.err, r.opened], [0, []]);
}
{
  const r = await run(LAN, { [H.lan]: { kind: "ok", seed: null } });
  eq("老电脑(state 不带协议号、不签名、没钉指纹)照常连", r.route, "lan");
  eq("hello 带协议号和最低要求", [globalThis.lastHello.proto, globalThis.lastHello.min], [m.PROTO, m.MIN_PEER_PROTO]);
  r.ch.close();
}
{
  const r = await run(LAN, { [H.lan]: { kind: "ok", seed: null, proto: 0 } });
  eq("电脑太旧:426 desktop_too_old", r.err, 426);
}
{
  const r = await run(LAN, { [H.lan]: { kind: "ok", phoneTooOld: true } });
  eq("手机太旧:426", r.err, 426);
}

// ── 合并握手:hello 紧跟 msg3,state 里带电脑名 / 快照
{
  globalThis.helloEarly = false;
  const r = await run(LAN, { [H.lan]: { kind: "ok" } });
  eq("hello 在电脑回 msg4 之前就发出了(省一个来回)", globalThis.helloEarly, true);
  const st = r.ch.takeFirstState();
  eq("第一帧 state 带电脑名和快照,只给一次", [st?.hello?.name, !!st?.agents, r.ch.takeFirstState()], ["MacBook", true, undefined]);
  r.ch.close();
}

// ── 几条路一起试
{
  const r = await run(ALL, { [H.lan]: { kind: "ok" }, [H.ts]: { kind: "hang" }, [H.relay]: { kind: "ok" } });
  await sleep(450);
  eq("局域网先通:用它,中继(晚 400ms)根本没发", [r.route, r.opened.includes(H.relay)], ["lan", false]);
  r.ch.close();
}
{
  const r = await run(ALL, { [H.lan]: { kind: "hang" }, [H.ts]: { kind: "close" }, [H.relay]: { kind: "ok" } });
  eq("直连都不通:400ms 后走中继", [r.route, r.ms >= 390 && r.ms < 1500], ["relay", true]);
  r.ch.close();
}
{
  const r = await run([{ base: RELAY }], { [H.relay]: { kind: "ok" } });
  eq("只有中继:不等 400ms", [r.route, r.ms < 200], ["relay", true]);
  r.ch.close();
}
{
  const r = await run(ALL, { [H.lan]: { kind: "badkey" }, [H.ts]: { kind: "close" }, [H.relay]: { kind: "ok" } });
  eq("局域网这个 IP 上是别人的电脑(连接码对不上):不算数,走中继", r.route, "relay");
  r.ch.close();
}
{
  const r = await run(ALL, { [H.lan]: { kind: "badkey" }, [H.ts]: { kind: "close" }, [H.relay]: { kind: "close" } });
  eq("全都不通、有一条说连接码不对:报 401(重新扫码)", r.err, 401);
}
{
  const r = await run(ALL, { [H.lan]: { kind: "ok" }, [H.relay]: { kind: "ok" } }, { secureOnly: true });
  eq("https 页面:只试中继", [r.route, r.opened], ["relay", [H.relay]]);
  r.ch.close();
}

// ── 电脑签名
{
  const r = await run(ALL, { [H.lan]: { kind: "ok", seed: OTHER }, [H.relay]: { kind: "ok" } }, { fp: FP });
  eq("局域网上是另一台电脑(指纹不对):这条路作废,走中继", r.route, "relay");
  r.ch.close();
}
{
  const r = await run(ALL, { [H.lan]: { kind: "ok", badsig: true }, [H.relay]: { kind: "ok", badsig: true } }, { fp: FP });
  eq("签名验不过:全断,报「不是那台电脑」", [r.err, r.code], [0, "host_mismatch"]);
}
{
  const r = await run(LAN, { [H.lan]: { kind: "ok", seed: null } }, { fp: FP });
  eq("钉了指纹、电脑却不签名(降级):断", r.code, "host_mismatch");
}
{
  const pinned = [];
  behave = { [H.lan]: { kind: "ok" } };
  const ch = new m.E2EChannel(LAN, CODE, "dev", "phone");
  ch.onPinned = (fp) => pinned.push(fp);
  await ch.ensure();
  eq("老链接(没带指纹):第一次连上记下指纹", [pinned, ch.hostFp], [[FP], FP]);
  ch.close();
}

// ── 走中继时后台探直连,通了换过去;旧通道等上面的连接关了再关
{
  const r = await run(ALL, { [H.lan]: { kind: "hang" }, [H.relay]: { kind: "ok" } });
  const ch = r.ch;
  const ups = [];
  ch.onUp((route, switched) => ups.push([route.kind, switched]));
  eq("先走中继", r.route, "relay");
  eq("该探直连", m.shouldProbe(ch.active?.kind, ch.allRoutes, false), true);
  const sock = ch.openSocket("/api/events");
  await sleep(30);
  eq("中继上开了一条 WS", sock.readyState, 1);
  behave[H.lan] = { kind: "ok" };
  const switched = await ch.probeDirect();
  eq("直连通了:换过去,通知各方重新订阅", [switched, ch.active?.kind, ups], [true, "lan", [["lan", true]]]);
  eq("旧通道上的 WS 不受影响(各方新的开好了再关它)", sock.readyState, 1);
  const s2 = ch.openSocket("/api/events");
  await sleep(30);
  eq("新开的 WS 在直连上", s2.readyState, 1);
  sock.close();
  eq("直连上再探:什么都不做", await ch.probeDirect(), false);
  ch.close();
}

// ── 局域网自动发现(阶段 2):电脑换了 IP,存的局域网地址不通、走着中继;发现的新地址并进来后探直连就换过去,
//    冒充的(局域网里有人广播同一个标记,但没有连接码)那条握手不过,不影响
{
  const NEW = "http://192.168.1.9:7788";
  const FAKE = "http://192.168.1.66:7788";
  const r = await run([{ base: LAN }, { base: RELAY }], { [H.lan]: { kind: "hang" }, [H.relay]: { kind: "ok" } });
  const ch = r.ch;
  eq("老地址不通:走中继", r.route, "relay");
  behave[hostOf(NEW)] = { kind: "ok", ms: 30 };
  behave[hostOf(FAKE)] = { kind: "badkey" };
  eq("并进发现的两条", ch.addFound([{ base: FAKE, kind: "lan" }, { base: NEW, kind: "lan" }]).length, 2);
  eq("探直连:换到发现的新地址", [await ch.probeDirect(), ch.active?.base], [true, NEW]);
  ch.close();
}
{
  // 一开始就连不上(老地址不通、没有中继):发现之后再试一轮就通
  const r = await run([{ base: LAN }], { [H.lan]: { kind: "close" } });
  eq("只有老地址:连不上", r.err, 0);
  behave[hostOf("http://192.168.1.9:7788")] = { kind: "ok" };
  r.ch.addFound([{ base: "http://192.168.1.9:7788", kind: "lan" }]);
  await r.ch.ensure();
  eq("发现后再试:连上新地址", r.ch.active?.base, "http://192.168.1.9:7788");
  r.ch.close();
}

// ── 回到前台:快速探活答不上来就扔掉通道(onDown),不等 8 秒
{
  const r = await run(LAN, { [H.lan]: { kind: "ok" } });
  const ch = r.ch;
  let downs = 0;
  ch.onDown(() => downs++);
  eq("通着时快速探活:通", await ch.check(300), true);
  behave[H.lan].deaf = true;
  const t0 = Date.now();
  const ok = await ch.check(300);
  eq("半开(不回话):300ms 判死、通道扔掉、onDown", [ok, Date.now() - t0 < 600, downs, ch.online], [false, true, 1, false]);
}

{
  const r = await run(LAN, { [H.lan]: { kind: "ok" } });
  const ch = r.ch;
  let downs = 0;
  ch.onDown(() => downs++);
  behave[H.lan].status = 401;
  eq("探活回 401(会话已不认):不算通,通道扔掉", [await ch.check(300), downs, ch.online], [false, 1, false]);
}
{
  const r = await run(LAN, { [H.lan]: { kind: "ok" } });
  behave[H.lan].status = 500;
  eq("探活回 500:不算通", await r.ch.check(300), false);
}

// ── 关掉通道时在途的一轮也停:不再接上没人管的连接(含还没到点的中继)
{
  behave = { [H.lan]: { kind: "hang" }, [H.ts]: { kind: "hang" }, [H.relay]: { kind: "ok", ms: 50 } };
  opened.length = 0;
  const ch = new m.E2EChannel(ALL, CODE, "dev", "phone");
  let ups = 0;
  ch.onUp(() => ups++);
  const p = ch.ensure().then(() => "ok", (e) => e.message);
  await sleep(50);
  ch.close();
  const res = await p;
  await sleep(600);
  eq("关掉后在途的 ensure 报「通道已关」、中继没再发起、没接上", [res, opened.map(hostOf).includes(H.relay), ups, ch.online], ["channel closed", false, 0, false]);
}
{
  behave = { [H.lan]: { kind: "ok", silent: true } }; // 握手完了不回 state:停在「等第一帧」
  opened.length = 0;
  const ch = new m.E2EChannel(LAN, CODE, "dev", "phone");
  let ups = 0;
  ch.onUp(() => ups++);
  const p = ch.ensure().then(() => "ok", (e) => e.message);
  await sleep(60);
  ch.close();
  eq("握手中途关掉:不接上、WS 关掉", [await p, ups, ch.online, wsOf(H.lan).every((w) => w.readyState === 3)], ["channel closed", 0, false, true]);
}

// ── 纯函数
eq("判断函数", [m.desktopTooOld({}), m.desktopTooOld({ proto: 0 }), m.desktopTooOld({ proto: 2 })], [false, true, false]);
eq("回到前台:20 秒以上换新通道,以内快速探活", [m.resumeAction(19_999), m.resumeAction(20_000)], ["probe", "fresh"]);

if (fails) {
  console.log(`${fails} 个失败`);
  process.exit(1);
}
console.log("全部通过");
process.exit(0);
