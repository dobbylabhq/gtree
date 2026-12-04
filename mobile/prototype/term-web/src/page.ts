// gtree 手机端的终端页:跑在 nsh 的 <WebView html> 里(iOS 是 WKWebView,网页版是 iframe)。
//
// 和 app 之间只有字符串消息(JSON):
//   app → 页面  {t:"w", d}              往 xterm 里写终端输出(app 已按帧合批,一帧最多一条)
//               {t:"theme", term, ui}   配色(app 从 theme.json 的 token 取,跟随深浅色)
//               {t:"mode", smart}       精简(路径可点) / 完整
//               {t:"busy", on}          agent 在干活:^C 要确认 / 按住才发
//               {t:"paste", d, enter}   「写一段」写好的文字:按括号粘贴写进去(程序开了 ?2004 时),再回车
//               {t:"focus"} {t:"blur"}  弹出 / 收起键盘
//               {t:"overlay", on}       app 那边有浮层盖着:Esc 交给 app 关最上层,不发给终端
//               {t:"lang", lang}        界面语言(en / ja / zh,跟手机网页的设置走);没收到之前按 navigator.language
//               {t:"tl-init"|"tl-live"|"tl-more"|"tl-lines", …}  终端时间线(见 timeline.ts;收到 tl-init 才进时间线模式)
//   页面 → app  {t:"tl-follow", on, have} 停在底部 = 跟随;{t:"tl-need", blocks, ranges} 要没拿到的历史
//   页面 → app  {t:"esc"}               有浮层时按了 Esc
//   页面 → app  {t:"ready", renderer}   页面起好了(之后才发 w)
//               {t:"in", d}             用户输入、快捷键、鼠标上报(SGR 滚轮)的字节
//               {t:"size", cols, rows, font, take}  量出来的列 × 行。`take`:要电脑按这个改 PTY 尺寸(打开了「用手机尺寸」,
//                                       或电脑是老版本不认 own);false 时只是告诉 app 量出来多少(调试 / 显示用)
//               {t:"release"}           关掉了「用手机尺寸」:尺寸还给电脑
//               {t:"path", path, line?, rect}  精简模式下点了路径(rect:页面里的位置,看图器从这里放大)
//               {t:"compose"}           点了「写一段」
//               {t:"copied", chars, how} / {t:"log", msg} / {t:"stress", fps}(测量用)
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import { type IBufferLine, Terminal } from "@xterm/xterm";
import { applyStatic, onLangChange, setTermLang, termT } from "./i18n";
import { setPalette, Timeline } from "./timeline";

declare global {
  interface Window {
    nsh?: { postMessage(data: string): void };
    __term?: unknown;
  }
}

type Out =
  | { t: "ready"; renderer: string }
  | { t: "in"; d: string }
  | { t: "size"; cols: number; rows: number; font: number; take: boolean }
  | { t: "release" }
  | { t: "path"; path: string; line?: number; rect: { x: number; y: number; w: number; h: number } }
  | { t: "compose" }
  | { t: "esc" }
  | { t: "copied"; chars: number; how: string }
  | { t: "log"; msg: string }
  | { t: "stress"; fps: number }
  | { t: "tl-follow"; on: boolean; have: number }
  | { t: "tl-need"; blocks: number[]; ranges: [number, number][] };

const sentLog: string[] = []; // 测试用:最近发出去的字节
const post = (m: Out) => {
  if (m.t === "in") {
    sentLog.push(m.d);
    if (sentLog.length > 50) sentLog.shift();
  }
  const s = JSON.stringify(m);
  if (window.nsh) window.nsh.postMessage(s);
  else console.log("→app", s);
};
const log = (msg: string) => post({ t: "log", msg });

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const wrap = $("wrap");
const host = $("term");
const overlay = $("links");
const bar = $("bar");
const panel = $("panel");
const panelText = $("panel-text");
const toast = $("toast");
const ctrlHint = $("ctrlhint");
const ccAsk = $("ccask");
const dpad = $("dpad");
const joy = $("joy");
const scroller = $("scroller");

const store = {
  get(k: string) {
    try {
      return localStorage.getItem(k);
    } catch {
      return null;
    }
  },
  set(k: string, v: string) {
    try {
      localStorage.setItem(k, v);
    } catch {}
  },
};

// ───────────── xterm ─────────────

const FONT_MIN = 8;
const FONT_MAX = 22;
const savedFont = Number(store.get("gtree.term.font"));
// 更纱黑体 Mono SC(子集,打包在页面里):半角正好是汉字的一半,中文和格子对齐、不再显得松;
// 也带 ⏺ ✻ ⎿ 这些符号,不会落到彩色 emoji。子集外的字回退到 gtree-cjk(PingFang 放大一点),见 page.css。
const FONT = '"gtree-mono", "SF Mono", ui-monospace, Menlo, "gtree-cjk", "PingFang SC", monospace';
const css = getComputedStyle(document.documentElement);
const cssVar = (k: string, d: string) => css.getPropertyValue(k).trim() || d;
const term = new Terminal({
  fontFamily: FONT,
  fontSize: savedFont >= FONT_MIN && savedFont <= FONT_MAX ? savedFont : 12,
  lineHeight: 1.15,
  scrollback: 5000,
  allowProposedApi: true,
  cursorBlink: false,
  macOptionIsMeta: true,
  rightClickSelectsWord: false,
  // 低对比度的字(程序按自己的主题写死颜色时)提亮,同桌面 gpui-term 的 min_contrast
  minimumContrastRatio: 3,
  // 第一帧就用页面 CSS 里(按深浅色)写好的颜色,不等 app 发主题
  theme: { background: cssVar("--term-bg", "#16181b"), foreground: cssVar("--term-fg", "#e6e4df") },
});
const fit = new FitAddon();
term.loadAddon(fit);
const uni = new Unicode11Addon();
term.loadAddon(uni);
term.unicode.activeVersion = "11";
term.open(host);
window.__term = term;
// 字体是内嵌的 data URL,解码要几十毫秒:好了以后让 xterm 按它重新量格子(否则格宽是回退字体的)
Promise.all([document.fonts?.load('12px "gtree-mono"', "中a⏺"), document.fonts?.load('12px "gtree-cjk"', "中")])
  .catch(() => {})
  .then(() => {
    term.options.fontFamily = `${FONT} `;
    term.options.fontFamily = FONT;
    layout();
  });

// 终端时间线:历史区(DOM,原生滚动)+ 实时区(就是这个 xterm)。app 发来 tl-init 才启用,否则是老的整屏同步
const tl = new Timeline({
  term,
  scroller,
  hist: $("hist"),
  pill: $("newpill"),
  cell: () => cellSize(),
  post: (m) => post(m as Out),
  onEnter: () => {
    document.body.classList.add("tl");
    term.options.scrollback = 0;
    layout();
  },
});
let tlVars = "";
/** 历史区的字号、行高、行宽跟着实时区的格子走(折行位置和终端一致);变了就重排历史 */
function syncTlVars() {
  if (!tl.on) return;
  const c = cellSize();
  const fs = term.options.fontSize ?? 12;
  const key = `${fs}/${c.h.toFixed(2)}/${term.cols}`;
  if (key === tlVars) return;
  tlVars = key;
  const r = document.documentElement.style;
  r.setProperty("--tl-fs", `${fs}px`);
  r.setProperty("--tl-lh", `${c.h}px`);
  r.setProperty("--tl-w", `${c.w * term.cols}px`);
  r.setProperty("--tl-cw", `${c.w}px`);
  tl.relayout();
}

let renderer = "dom";
let glAddon: WebglAddon | undefined;
try {
  const gl = new WebglAddon();
  glAddon = gl;
  gl.onContextLoss(() => {
    gl.dispose();
    renderer = "dom (webgl lost)";
    log("webgl context lost, back to DOM renderer");
  });
  term.loadAddon(gl);
  renderer = "webgl";
} catch (e) {
  renderer = "dom";
  log(`webgl unavailable: ${String(e)}`);
}

// ───────────── 输入:xterm → app,带一次性 Ctrl ─────────────

let ctrlArmed = false;
const ctrlKey = bar.querySelector<HTMLElement>('[data-k="ctrl"]')!;
const setCtrl = (on: boolean) => {
  ctrlArmed = on;
  ctrlKey.classList.toggle("on", on);
  ctrlHint.hidden = !on;
};
// 在拼音还没上屏时粘贴,WKWebView 会把同一段字发两次(一次括号粘贴包着,一次不包)。粘贴后 1 秒内去重。
let pasted: { text: string; t: number; sent: boolean } | null = null;
const norm = (s: string) => s.replace(/\r?\n/g, "\r");
const send = (d: string) => {
  typedAt = Date.now();
  if (pasted && performance.now() - pasted.t < 1000) {
    const plain = norm(pasted.text);
    const isBracketed = d === `\x1b[200~${plain}\x1b[201~`;
    if (isBracketed || d === plain) {
      if (pasted.sent) return;
      pasted.sent = true;
    }
  }
  post({ t: "in", d });
};

term.onData((d) => {
  if (ctrlArmed && d.length === 1) {
    const c = d.toLowerCase().charCodeAt(0);
    setCtrl(false);
    if ((c >= 97 && c <= 122) || (c >= 64 && c <= 95)) return send(String.fromCharCode(c & 0x1f));
    if (d === " ") return send("\x00");
  }
  send(d);
});
term.onBinary((d) => send(d));

// xterm 的隐藏输入框不清空:退格被它拦下(框里的字还在),之后输入法上屏时它按「框里新增的那段」取字,
// 会取错(实测:先打 ab、退格、再用输入法打「你」,发出去的是 "b")。每次发完、不在组字时清空它。
const ta = term.textarea!;
ta.setAttribute("autocorrect", "off");
ta.setAttribute("autocapitalize", "off");
ta.setAttribute("spellcheck", "false");
ta.addEventListener("paste", (e) => {
  const text = e.clipboardData?.getData("text/plain") ?? "";
  if (text) pasted = { text, t: performance.now(), sent: false };
}, true);
let composing = false;
ta.addEventListener("compositionstart", () => (composing = true));
ta.addEventListener("compositionend", () => {
  composing = false;
  setTimeout(() => !composing && (ta.value = ""), 0);
});
term.onData(() => {
  setTimeout(() => !composing && (ta.value = ""), 0);
});

// ───────────── 快捷键条 ─────────────
// 一屏放得下:Esc Tab ⇧Tab [方向] Ctrl [写一段] | ^C ↩(右边两个钉住)。
// ⇧Tab 下面小字「模式」:Claude Code 里它在 默认 / 自动接受编辑 / 计划 / 自动 之间轮换(同电脑上按 shift+tab,发的是同一串 ESC [ Z)。
// 按下就处理并 preventDefault:不抢 xterm 隐藏输入框的焦点,键盘不收起。

const keyBytes = (k: string): string => {
  const app = term.modes.applicationCursorKeysMode;
  const arrow = (c: string) => (app ? `\x1bO${c}` : `\x1b[${c}`);
  switch (k) {
    case "esc": return "\x1b";
    case "tab": return "\t";
    case "stab": return "\x1b[Z";
    case "up": return arrow("A");
    case "down": return arrow("B");
    case "right": return arrow("C");
    case "left": return arrow("D");
    case "cc": return "\x03";
    case "enter": return "\r";
  }
  return "";
};
const sendKey = (k: string) => {
  const b = keyBytes(k);
  setCtrl(false);
  if (b) send(b);
};

let busy = false;
const swallow = (e: Event) => e.preventDefault();
// 按下时只 preventDefault(保住 xterm 输入框的焦点、键盘不收);键在抬手且没移动时才发,手指滑过不会误发。
for (const el of [bar, dpad, ccAsk]) el.addEventListener("mousedown", swallow);
for (const el of [dpad, ccAsk]) el.addEventListener("touchstart", swallow, { passive: false });

// 方向键:按住往一个方向拖 = 连续发那个方向(像摇杆),松手停;轻点弹出四向小面板。
const DIRS = ["up", "down", "left", "right"] as const;
type Dir = (typeof DIRS)[number];
let repeatTimer: ReturnType<typeof setTimeout> | undefined;
function startRepeat(dir: Dir) {
  clearTimeout(repeatTimer);
  sendKey(dir);
  const again = (delay: number) => {
    repeatTimer = setTimeout(() => {
      sendKey(dir);
      again(Math.max(45, delay * 0.8));
    }, delay);
  };
  again(320);
}
const stopRepeat = () => clearTimeout(repeatTimer);

function placeAbove(el: HTMLElement, anchor: HTMLElement, w: number) {
  const a = anchor.getBoundingClientRect();
  const left = Math.max(6, Math.min(window.innerWidth - w - 6, a.left + a.width / 2 - w / 2));
  el.style.left = `${left}px`;
}

const dirKey = bar.querySelector<HTMLElement>('[data-k="dir"]')!;
let joyState: { id: number; x: number; y: number; t: number; dir: Dir | null; moved: boolean } | null = null;
dirKey.addEventListener("pointerdown", (e) => {
  e.preventDefault();
  e.stopPropagation();
  dirKey.setPointerCapture?.(e.pointerId);
  dirKey.classList.add("down");
  joyState = { id: e.pointerId, x: e.clientX, y: e.clientY, t: performance.now(), dir: null, moved: false };
  placeAbove(joy, dirKey, 112);
});
dirKey.addEventListener("pointermove", (e) => {
  if (!joyState || e.pointerId !== joyState.id) return;
  const dx = e.clientX - joyState.x;
  const dy = e.clientY - joyState.y;
  const d = Math.hypot(dx, dy);
  if (d > 6 && joy.hidden) {
    joy.hidden = false;
    dpad.hidden = true;
  }
  const knob = joy.querySelector("b") as HTMLElement;
  const k = Math.min(1, 30 / Math.max(1, d));
  knob.style.transform = `translate(${dx * k}px, ${dy * k}px)`;
  let dir: Dir | null = null;
  if (d > 14) dir = Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? "right" : "left") : dy > 0 ? "down" : "up";
  if (dir !== joyState.dir) {
    joyState.dir = dir;
    for (const i of Array.from(joy.querySelectorAll("i"))) i.classList.toggle("on", !!dir && i.classList.contains(dir[0]));
    if (dir) {
      joyState.moved = true;
      startRepeat(dir);
    } else stopRepeat();
  }
});
const endJoy = (e: PointerEvent) => {
  if (!joyState || e.pointerId !== joyState.id) return;
  stopRepeat();
  dirKey.classList.remove("down");
  joy.hidden = true;
  const tap = !joyState.moved && performance.now() - joyState.t < 350;
  joyState = null;
  if (tap) toggleDpad();
};
dirKey.addEventListener("pointerup", endJoy);
dirKey.addEventListener("pointercancel", endJoy);

let dpadTimer: ReturnType<typeof setTimeout> | undefined;
function toggleDpad(show = dpad.hidden !== false) {
  dpad.hidden = !show;
  clearTimeout(dpadTimer);
  if (show) {
    placeAbove(dpad, dirKey, 180);
    dpadTimer = setTimeout(() => (dpad.hidden = true), 6000);
  }
}
dpad.addEventListener("pointerdown", (e) => {
  e.preventDefault();
  const el = (e.target as HTMLElement).closest<HTMLElement>("[data-d]");
  if (!el) return;
  el.classList.add("down");
  el.setPointerCapture?.(e.pointerId);
  clearTimeout(dpadTimer);
  startRepeat(el.dataset.d as Dir);
  const up = () => {
    stopRepeat();
    el.classList.remove("down");
    dpadTimer = setTimeout(() => (dpad.hidden = true), 6000);
    el.removeEventListener("pointerup", up);
    el.removeEventListener("pointercancel", up);
  };
  el.addEventListener("pointerup", up);
  el.addEventListener("pointercancel", up);
});

// ^C:agent 在干活时有风险 —— 点一下先问「打断它?」,按住直接打断
const ccKey = bar.querySelector<HTMLElement>('[data-k="cc"]')!;
let ccTimer: ReturnType<typeof setTimeout> | undefined;
let ccFired = false;
let askTimer: ReturnType<typeof setTimeout> | undefined;
function showAsk(on: boolean) {
  ccAsk.hidden = !on;
  clearTimeout(askTimer);
  if (on) askTimer = setTimeout(() => (ccAsk.hidden = true), 4000);
}
ccKey.addEventListener("pointerdown", (e) => {
  e.preventDefault();
  e.stopPropagation();
  ccKey.classList.add("down");
  ccFired = false;
  if (!busy) return;
  ccTimer = setTimeout(() => {
    ccFired = true;
    ccKey.classList.remove("down");
    showAsk(false);
    navigator.vibrate?.(15);
    sendKey("cc");
    flashToast(termT().interrupted);
  }, 550);
});
const ccUp = (cancel: boolean) => {
  clearTimeout(ccTimer);
  ccKey.classList.remove("down");
  if (ccFired || cancel) return;
  if (busy) showAsk(ccAsk.hidden !== false);
  else sendKey("cc");
};
ccKey.addEventListener("pointerup", () => ccUp(false));
ccKey.addEventListener("pointercancel", () => ccUp(true));
$("cc-yes").addEventListener("pointerdown", (e) => {
  e.preventDefault();
  showAsk(false);
  sendKey("cc");
  flashToast(termT().interrupted);
});

let keyDown: { el: HTMLElement; id: number; x: number; y: number } | null = null;
bar.addEventListener("pointerdown", (e) => {
  e.preventDefault();
  const el = (e.target as HTMLElement).closest<HTMLElement>("[data-k]");
  if (!el) return;
  const k = el.dataset.k!;
  if (k === "dir" || k === "cc") return; // 自己处理
  el.classList.add("down");
  keyDown = { el, id: e.pointerId, x: e.clientX, y: e.clientY };
});
bar.addEventListener("pointermove", (e) => {
  if (keyDown && e.pointerId === keyDown.id && Math.hypot(e.clientX - keyDown.x, e.clientY - keyDown.y) > 8) {
    keyDown.el.classList.remove("down");
    keyDown = null; // 滑动了:不算按键
  }
});
bar.addEventListener("pointercancel", () => {
  keyDown?.el.classList.remove("down");
  keyDown = null;
});
bar.addEventListener("pointerup", (e) => {
  if (!keyDown || e.pointerId !== keyDown.id) return;
  const el = keyDown.el;
  keyDown = null;
  setTimeout(() => el.classList.remove("down"), 90);
  const k = el.dataset.k!;
  if (k === "ctrl") return setCtrl(!ctrlArmed);
  if (k === "compose") {
    term.blur();
    setCtrl(false);
    return post({ t: "compose" });
  }
  sendKey(k);
});

// Esc:先关页面里最上面一层(选择文本面板 → ^C 确认 → 方向键盘),再交给 app 的浮层(看图器等);
// 都没有时原样给终端(Esc 是程序要用的键)
let appOverlay = false;
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  const eat = () => {
    e.preventDefault();
    e.stopPropagation();
  };
  if (!panel.hidden) {
    eat();
    closePanel();
  } else if (!ccAsk.hidden) {
    eat();
    ccAsk.hidden = true;
  } else if (!dpad.hidden) {
    eat();
    dpad.hidden = true;
  } else if (appOverlay) {
    eat();
    post({ t: "esc" });
  }
}, true);

// 点到别处收起浮层
document.addEventListener("pointerdown", (e) => {
  const t = e.target as HTMLElement;
  if (!dpad.hidden && !dpad.contains(t) && !dirKey.contains(t)) dpad.hidden = true;
  if (!ccAsk.hidden && !ccAsk.contains(t) && !ccKey.contains(t)) ccAsk.hidden = true;
}, true);

// ───────────── 尺寸:fit + visualViewport ─────────────

/** 镜像显示中(电脑正在用,见下面「电脑正在用」):电脑的列 × 行 */
let mirror: { cols: number; rows: number } | null = null;
let lastSize = "";
const reportSize = () => {
  // 镜像显示(按电脑的尺寸看)时 xterm 是电脑的列 × 行,不是手机的:不报
  if (mirror) return;
  const s = `${term.cols}x${term.rows}`;
  if (s === lastSize) return;
  lastSize = s;
  post({ t: "size", cols: term.cols, rows: term.rows, font: term.options.fontSize ?? 12, take: takeSize() });
};
term.onResize(reportSize);

let fitQueued = false;
const layout = () => {
  if (fitQueued) return;
  fitQueued = true;
  requestAnimationFrame(() => {
    fitQueued = false;
    const vv = window.visualViewport;
    // 键盘弹出时 visualViewport 变矮:整页跟着可见区域走,快捷键条贴在键盘上方。
    // app 自己已经按键盘缩小了 WebView 时,两者相等,这里就是 0。
    const h = vv ? vv.height : window.innerHeight;
    const top = vv ? vv.offsetTop : 0;
    wrap.style.height = `${Math.round(h)}px`;
    wrap.style.transform = `translateY(${Math.round(top)}px)`;
    document.documentElement.style.setProperty("--bar-h", `${bar.offsetHeight}px`);
    // 时间线模式:实时区正好一屏高(停在底部时就是电脑上那一屏),历史在它上面
    if (mirror) {
      // 镜像显示:xterm 保持电脑的列 × 行,字号按「正好铺满宽度 × 捏合的倍数」;放大后宽出去的横向平移看
      mirrorFont();
      const c = cellSize();
      host.style.width = `${Math.ceil(c.w * mirror.cols) + 8}px`;
      if (tl.on) host.style.height = `${Math.ceil(c.h * mirror.rows)}px`;
    } else {
      host.style.width = "";
      if (tl.on) host.style.height = `${scroller.clientHeight}px`;
      try {
        fit.fit();
      } catch {}
    }
    reportSize();
    syncTlVars();
    if (tl.on) tl.layout(false);
    scheduleLinks();
  });
};
new ResizeObserver(layout).observe(host);
window.visualViewport?.addEventListener("resize", layout);
window.visualViewport?.addEventListener("scroll", layout);
window.addEventListener("orientationchange", () => setTimeout(layout, 60));
window.addEventListener("resize", layout);
// iOS 会为了让聚焦的输入框露出来去滚整个文档;本页不滚
window.addEventListener("scroll", () => window.scrollTo(0, 0));

// ───────────── 尺寸归谁:镜像显示 + 「用手机尺寸」 ─────────────
// 一个终端只有一个尺寸(docs/mobile.md 第八节)。默认是电脑的 —— 手机看终端不影响电脑:电脑发来 own=false,
// 这里按电脑的列 × 行显示,字号缩到正好铺满宽度(双指捏合放大、宽出去的横向平移,横屏自然更大),输入照常。
// 顶上的「用手机尺寸」打开了才把手机的尺寸报给电脑(own 变 true);电脑上点了 / 按了键会收回(own 变回 false,开关跟着关),
// 锁屏 / 切后台 / 断开 / 离开终端页也都还给电脑。电脑是老版本(消息里没有 own)时照旧一直报手机的尺寸。

const OWN_TEXT = () => termT().own;
const ownbar = $("ownbar");
// 静态文字(page.html 里的 data-i18n)按语言填上;换了语言时动态拼的也重画
applyStatic();
onLangChange(() => {
  renderOwnbar();
});
/** 电脑认 own(新版):显示开关,默认按电脑的尺寸看 */
let ownKnown = false;
/** 电脑是老版本(时间线消息里没有 own):一直按手机的尺寸,不显示开关 */
let legacy = false;
/** 打开了「用手机尺寸」 */
let wantOwn = false;
let wantAt = 0;
/** 电脑说终端此刻按这台手机的尺寸 */
let owned = false;
/** 镜像显示时捏合的放大倍数(1 = 正好铺满宽度) */
let mirrorZoom = 1;
/** 格宽 / 字号(量一次记下,算「铺满宽度的字号」用) */
let cellRatio = 0;
/** 最近在手机上打过字:之后的输出把光标滚进可见范围(放大看的时候) */
let typedAt = 0;

/** 这次报的尺寸要不要电脑照着改。还没收到电脑的第一条消息时不改(新版电脑默认不让手机改尺寸) */
function takeSize() {
  return legacy || wantOwn;
}

function renderOwnbar() {
  ownbar.hidden = !ownKnown || !tl.on;
  const [label, btn] = owned ? [OWN_TEXT().phone, OWN_TEXT().back] : wantOwn ? [OWN_TEXT().wait, ""] : [OWN_TEXT().desk, OWN_TEXT().use];
  ownbar.innerHTML = `<span class="l">${label}</span>${btn ? `<span class="b">${btn}</span>` : ""}`;
  ownbar.classList.toggle("on", owned);
}

/** 镜像显示的字号:铺满宽度的字号 × 捏合倍数 */
function mirrorFont() {
  if (!mirror) return;
  const fs = term.options.fontSize ?? 12;
  const c = cellSize();
  if (c.w > 0 && term.cols === mirror.cols) cellRatio = c.w / fs;
  if (!cellRatio) return;
  const avail = scroller.clientWidth - 12;
  const fit = avail / (mirror.cols * cellRatio);
  // 往下取整:差一点点也会多出一截横向滚动
  const want = Math.max(3, Math.min(FONT_MAX, Math.floor(fit * mirrorZoom * 4) / 4));
  if (want !== fs) term.options.fontSize = want;
}

function enterMirror(cols: number, rows: number) {
  const first = !mirror;
  mirror = { cols, rows };
  if (first) {
    mirrorZoom = 1;
    document.body.classList.add("mirror");
  }
  if (term.cols !== cols || term.rows !== rows) term.resize(cols, rows);
  log(`mirror ${cols}x${rows}`);
  layout();
}

function exitMirror() {
  if (!mirror) return;
  mirror = null;
  document.body.classList.remove("mirror");
  scroller.scrollLeft = 0;
  // 回到手机自己的字号
  term.options.fontSize = savedFontNow();
  lastSize = "";
  log("mirror off");
  layout();
}

function savedFontNow() {
  const f = Number(store.get("gtree.term.font"));
  return f >= FONT_MIN && f <= FONT_MAX ? f : 12;
}

/** 电脑说终端此刻按不按这台手机的尺寸。`own` 没有 = 老版本电脑:一直按手机的尺寸。 */
function setOwn(own: unknown, cols: unknown, rows: unknown) {
  if (typeof own !== "boolean") {
    if (ownKnown || legacy) return;
    // 老版本:报一次手机的尺寸(之前的 size 都是 take=false),之后一直报
    legacy = true;
    lastSize = "";
    reportSize();
    return;
  }
  const was = ownKnown;
  ownKnown = true;
  owned = own;
  if (own) {
    exitMirror();
  } else {
    // 电脑收回了(或从没给过):开关关掉。刚点了开关、电脑那头还没换过来(防抖最多 0.8 秒)时不算
    if (wantOwn && Date.now() - wantAt > 2000) {
      wantOwn = false;
      flashToast(OWN_TEXT().lost);
    }
    const c = Number(cols), r = Number(rows);
    if (!wantOwn && c > 0 && r > 0 && (!mirror || mirror.cols !== c || mirror.rows !== r)) enterMirror(c, r);
  }
  if (!was || ownbar.dataset.k !== `${owned}/${wantOwn}`) {
    ownbar.dataset.k = `${owned}/${wantOwn}`;
    renderOwnbar();
  }
}

ownbar.addEventListener("click", (e) => {
  if (!(e.target as HTMLElement).closest(".b")) return;
  if (owned || wantOwn) {
    // 还给电脑:回到按电脑尺寸显示(电脑那头的 live 会带来新的列 × 行)
    wantOwn = false;
    owned = false;
    post({ t: "release" });
    log("give back");
  } else {
    wantOwn = true;
    wantAt = Date.now();
    exitMirror();
    // exitMirror 里 fit 完会报一次(take=true);尺寸刚好没变时这里补报
    requestAnimationFrame(() => requestAnimationFrame(() => {
      if (wantOwn && !owned) post({ t: "size", cols: term.cols, rows: term.rows, font: term.options.fontSize ?? 12, take: true });
    }));
    log("use phone size");
  }
  ownbar.dataset.k = `${owned}/${wantOwn}`;
  renderOwnbar();
});

/** 放大看的时候,打完字光标跑到视野外了就横向滚过去 */
function revealCursor() {
  if (!mirror || Date.now() - typedAt > 3000 || scroller.scrollWidth <= scroller.clientWidth) return;
  const c = cellSize();
  const sr = scroller.getBoundingClientRect();
  const x = c.x - sr.left + scroller.scrollLeft + term.buffer.active.cursorX * c.w;
  const pad = c.w * 4;
  if (x < scroller.scrollLeft + pad) scroller.scrollLeft = Math.max(0, x - pad);
  else if (x > scroller.scrollLeft + scroller.clientWidth - pad) scroller.scrollLeft = x - scroller.clientWidth + pad;
}

// ───────────── 网格坐标 ─────────────

const screenEl = () => host.querySelector<HTMLElement>(".xterm-screen")!;
const cellSize = () => {
  const r = screenEl().getBoundingClientRect();
  return { w: r.width / term.cols, h: r.height / term.rows, x: r.left, y: r.top };
};
/** 触点 → 视口里的格子(0 起)。 */
const cellAt = (cx: number, cy: number) => {
  const c = cellSize();
  return {
    col: Math.max(0, Math.min(term.cols - 1, Math.floor((cx - c.x) / c.w))),
    row: Math.max(0, Math.min(term.rows - 1, Math.floor((cy - c.y) / c.h))),
  };
};

/** 一行的文字 + 每个字符所在的列(宽字符占两格,translateToString 只给一个字符)。 */
function lineText(line: IBufferLine | undefined) {
  let s = "";
  const cols: number[] = [];
  if (!line) return { s, cols };
  for (let x = 0; x < line.length; x++) {
    const cell = line.getCell(x);
    if (!cell) break;
    if (cell.getWidth() === 0) continue;
    const ch = cell.getChars() || " ";
    for (let i = 0; i < ch.length; i++) {
      s += ch[i];
      cols.push(x);
    }
  }
  return { s, cols };
}

// ───────────── 看懂模式:认出路径,画下划线,点了告诉 app ─────────────

let smart = true;
interface Hit { row: number; col: number; len: number; path: string; line?: number }
let hits: Hit[] = [];
const PATH_RE = /(?:\.{0,2}\/)?(?:[\w@.-]+\/)+[\w@.-]+\.[A-Za-z0-9]{1,8}(?::(\d+)(?::\d+)?)?/g;

// 和 xterm 同一帧重画下划线(onRender 里同步做):输出滚动时不会错一行。一屏几十行的正则,很便宜。
function scheduleLinks() {
  scanLinks();
}
function scanLinks() {
  hits = [];
  if (smart) {
    const buf = term.buffer.active;
    for (let r = 0; r < term.rows; r++) {
      const { s, cols } = lineText(buf.getLine(buf.viewportY + r));
      PATH_RE.lastIndex = 0;
      let m: RegExpExecArray | null;
      while ((m = PATH_RE.exec(s))) {
        const start = m.index;
        const end = start + m[0].length - 1;
        const path = m[0].replace(/:\d+(?::\d+)?$/, "");
        if (/^\d|^\.+$/.test(path) || path.includes("://")) continue;
        hits.push({ row: r, col: cols[start], len: cols[end] - cols[start] + 1, path, line: m[1] ? Number(m[1]) : undefined });
      }
    }
  }
  drawLinks();
}
function drawLinks() {
  overlay.textContent = "";
  if (!hits.length) return;
  const c = cellSize();
  const base = wrap.getBoundingClientRect();
  const frag = document.createDocumentFragment();
  for (const h of hits) {
    const u = document.createElement("div");
    u.className = "u";
    u.style.left = `${c.x - base.left + h.col * c.w}px`;
    u.style.top = `${c.y - base.top + (h.row + 1) * c.h - 2}px`;
    u.style.width = `${h.len * c.w}px`;
    frag.appendChild(u);
  }
  overlay.appendChild(frag);
}
term.onRender(scheduleLinks);
term.onScroll(scheduleLinks);
const hitAt = (row: number, col: number) => hits.find((h) => h.row === row && col >= h.col && col < h.col + h.len);

// ───────────── 触摸:滚动 / 轻点 / 长按 → 选择文本面板 / 双指捏合改字号 ─────────────

type Gesture = "none" | "scroll" | "long" | "pinch";
let g: Gesture = "none";
let sx = 0, sy = 0, lx = 0, ly = 0, acc = 0, t0 = 0;
let pressTimer: ReturnType<typeof setTimeout> | undefined;
let velocity = 0, lastMoveT = 0, inertia = 0;
let pinch = { d0: 1, f0: 12 };

const mouseOn = () => term.modes.mouseTrackingMode !== "none";
/** 按行滚:鼠标上报开着时转成 SGR 滚轮发给程序(Claude Code 自己翻页),否则滚 xterm 的回滚区。 */
function scrollBy(lines: number, cx: number, cy: number) {
  if (!lines) return;
  if (mouseOn()) {
    const { col, row } = cellAt(cx, cy);
    const btn = lines < 0 ? 64 : 65; // 64 上 65 下
    send(`\x1b[<${btn};${col + 1};${row + 1}M`.repeat(Math.abs(lines)));
  } else {
    term.scrollLines(lines);
  }
}

const touchDist = (e: TouchEvent) => Math.hypot(e.touches[0].clientX - e.touches[1].clientX, e.touches[0].clientY - e.touches[1].clientY);

function setFont(size: number) {
  if (mirror) {
    // 按电脑尺寸看时捏合 = 放大缩小(不改列数、不记字号):最小铺满宽度,最多放大到 4 倍
    const fs = term.options.fontSize ?? 12;
    const fit = fs / mirrorZoom;
    const z = Math.max(1, Math.min(4, size / fit));
    if (Math.abs(z - mirrorZoom) < 0.02) return;
    // 以屏幕中线为准缩放:放大后视野中心还是原来那一块
    const mid = (scroller.scrollLeft + scroller.clientWidth / 2) / Math.max(1, scroller.scrollWidth);
    mirrorZoom = z;
    mirrorFont();
    layout();
    requestAnimationFrame(() => (scroller.scrollLeft = mid * scroller.scrollWidth - scroller.clientWidth / 2));
    return;
  }
  size = Math.max(FONT_MIN, Math.min(FONT_MAX, Math.round(size * 2) / 2));
  if (size === term.options.fontSize) return;
  term.options.fontSize = size;
  try {
    fit.fit();
  } catch {}
  lastSize = "";
  reportSize();
  syncTlVars();
  scheduleLinks();
  store.set("gtree.term.font", String(size));
  flashToast(termT().fontInfo(size, term.cols));
}

const opts = { passive: false, capture: true } as const;
/** 时间线模式且程序没要鼠标:滚动交给浏览器原生做(跟手、惯性都是系统的),这里只认轻点 / 长按 / 捏合 */
let nativeScroll = false;
host.addEventListener("touchstart", (e) => {
  nativeScroll = tl.on && !mouseOn();
  // 不让浏览器滚页 / 放大 / 合成鼠标事件(那会被 xterm 当点击上报);原生滚动时只在两指捏合时拦
  if (!nativeScroll || e.touches.length >= 2) e.preventDefault();
  e.stopPropagation();
  if (e.touches.length === 2) {
    // 第二根手指:改成捏合调字号
    clearTimeout(pressTimer);
    cancelAnimationFrame(inertia);
    g = "pinch";
    pinch = { d0: Math.max(20, touchDist(e)), f0: term.options.fontSize ?? 12 };
    return;
  }
  if (e.touches.length !== 1) return;
  cancelAnimationFrame(inertia);
  const t = e.touches[0];
  sx = lx = t.clientX;
  sy = ly = t.clientY;
  acc = 0;
  velocity = 0;
  t0 = lastMoveT = performance.now();
  g = "none";
  pressTimer = setTimeout(() => {
    // 长按:直接打开「选择文本」面板(系统原生选中),滚到按住的那一行
    g = "long";
    navigator.vibrate?.(10);
    const { col, row } = cellAt(sx, sy);
    openPanel(term.buffer.active.viewportY + row, col);
  }, 450);
}, opts);

/** 全屏程序(不收滚轮的那种)里往上翻:翻不到它更早的内容,说一次就够(以前历史区顶上常驻一句「备用屏」的说明) */
let fullHinted = false;
function hintFullScreen(dy: number) {
  if (fullHinted || dy < 40 || !tl.on || !tl.fullScreen || mouseOn() || scroller.scrollTop > 0) return;
  fullHinted = true;
  flashToast(termT().fullScreenHint, 3000);
}

host.addEventListener("touchmove", (e) => {
  if (!nativeScroll || g === "pinch" || e.touches.length >= 2) e.preventDefault();
  e.stopPropagation();
  if (g === "pinch") {
    if (e.touches.length >= 2) setFont(pinch.f0 * (touchDist(e) / pinch.d0));
    return;
  }
  if (e.touches.length !== 1 || g === "long") return;
  const t = e.touches[0];
  if (g === "none" && Math.hypot(t.clientX - sx, t.clientY - sy) > 8) {
    clearTimeout(pressTimer);
    g = "scroll";
  }
  if (g === "scroll") hintFullScreen(t.clientY - sy);
  if (nativeScroll) return;
  // 按电脑尺寸放大看时:程序要鼠标(滚动转成滚轮发给它),横向的拖动还是自己平移
  if (mirror && g === "scroll") scroller.scrollLeft -= t.clientX - lx;
  if (g === "scroll") {
    const now = performance.now();
    const dy = t.clientY - ly;
    velocity = dy / Math.max(1, now - lastMoveT);
    lastMoveT = now;
    acc += dy;
    const ch = cellSize().h;
    const lines = Math.trunc(acc / ch);
    if (lines) {
      acc -= lines * ch;
      scrollBy(-lines, t.clientX, t.clientY); // 手指往下拖 = 看上面的内容
    }
  }
  lx = t.clientX;
  ly = t.clientY;
}, opts);

host.addEventListener("touchend", (e) => {
  // 原生滚动的手势松手后惯性归浏览器;轻点要拦掉合成的鼠标事件
  if (!(nativeScroll && g === "scroll")) e.preventDefault();
  e.stopPropagation();
  clearTimeout(pressTimer);
  if (g === "pinch") {
    if (e.touches.length === 0) g = "none";
    return;
  }
  if (nativeScroll && g === "scroll") {
    g = "none";
    return;
  }
  const dt = performance.now() - t0;
  if (g === "none" && dt < 450) {
    // 轻点:精简模式下点中路径就打开;否则弹键盘
    const { col, row } = cellAt(sx, sy);
    const h = smart ? hitAt(row, col) : undefined;
    if (h) {
      const c = cellSize();
      post({ t: "path", path: h.path, line: h.line, rect: { x: c.x + h.col * c.w, y: c.y + h.row * c.h, w: h.len * c.w, h: c.h } });
      return;
    }
    term.focus();
  } else if (g === "scroll") {
    // 松手后的惯性:速度按帧衰减
    let v = velocity * 16;
    const ch = cellSize().h;
    const step = () => {
      if (Math.abs(v) < 0.5) return;
      acc += v;
      const lines = Math.trunc(acc / ch);
      if (lines) {
        acc -= lines * ch;
        scrollBy(-lines, lx, ly);
      }
      v *= 0.92;
      inertia = requestAnimationFrame(step);
    };
    if (Math.abs(v) > 2) inertia = requestAnimationFrame(step);
  }
  g = "none";
}, opts);
host.addEventListener("touchcancel", () => {
  clearTimeout(pressTimer);
  g = "none";
}, opts);

// ───────────── 鼠标(桌面浏览器上开网页版):轻点 = 打开路径 / 弹键盘;拖动选字交给 xterm ─────────────
let mdown: { x: number; y: number } | null = null;
const openHit = (cx: number, cy: number): boolean => {
  if (!smart) return false;
  const { col, row } = cellAt(cx, cy);
  const h = hitAt(row, col);
  if (!h) return false;
  const c = cellSize();
  post({ t: "path", path: h.path, line: h.line, rect: { x: c.x + h.col * c.w, y: c.y + h.row * c.h, w: h.len * c.w, h: c.h } });
  return true;
};
host.addEventListener("pointerdown", (e) => {
  if (e.pointerType === "mouse" && e.button === 0) mdown = { x: e.clientX, y: e.clientY };
}, true);
// 点中路径时别让 xterm 把这次点击当鼠标上报发给程序
host.addEventListener("mousedown", (e) => {
  if (smart && e.button === 0 && openHitProbe(e.clientX, e.clientY)) e.stopPropagation();
}, true);
const openHitProbe = (cx: number, cy: number) => {
  const { col, row } = cellAt(cx, cy);
  return !!hitAt(row, col);
};
host.addEventListener("pointerup", (e) => {
  if (e.pointerType !== "mouse" || e.button !== 0 || !mdown) return;
  const moved = Math.hypot(e.clientX - mdown.x, e.clientY - mdown.y);
  mdown = null;
  if (moved > 4 || term.hasSelection()) return;
  if (!openHit(e.clientX, e.clientY)) term.focus();
}, true);

async function copyText(text: string): Promise<string | null> {
  if (!text) return null;
  try {
    await navigator.clipboard.writeText(text);
    return "clipboard";
  } catch {}
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.cssText = "position:fixed;top:0;left:0;opacity:0;font-size:16px";
    document.body.appendChild(ta);
    ta.select();
    ta.setSelectionRange(0, text.length);
    const ok = document.execCommand("copy");
    ta.remove();
    if (ok) return "execCommand";
  } catch {}
  return null;
}

// ───────────── 「选择文本」面板:系统自己的选中 / 复制 ─────────────
// 长按就打开它。内容是打开那一刻的快照:输出还在刷也不动,选区跟得住;关掉后终端照常。

/** 整个缓冲区的文字(软折行接回一行),以及每个缓冲区行落在第几行。 */
function bufferText(): { text: string; lineOf: number[] } {
  const buf = term.buffer.active;
  const lines: string[] = [];
  const lineOf: number[] = [];
  for (let y = 0; y < buf.length; y++) {
    const l = buf.getLine(y);
    if (!l) {
      lineOf.push(Math.max(0, lines.length - 1));
      continue;
    }
    const s = l.translateToString(true);
    if (l.isWrapped && lines.length) lines[lines.length - 1] += s;
    else lines.push(s);
    lineOf.push(lines.length - 1);
  }
  while (lines.length && lines[lines.length - 1] === "") lines.pop();
  return { text: lines.join("\n"), lineOf };
}
let focusedBeforePanel = false;
function openPanel(absRow?: number, col?: number) {
  focusedBeforePanel = document.activeElement === term.textarea;
  term.blur();
  setCtrl(false);
  dpad.hidden = true;
  ccAsk.hidden = true;
  const { text, lineOf } = bufferText();
  panelText.textContent = text;
  panel.hidden = false;
  requestAnimationFrame(() => {
    const node = panelText.firstChild;
    if (absRow === undefined || !node) {
      panelText.scrollTop = panelText.scrollHeight;
      return;
    }
    const li = lineOf[Math.min(lineOf.length - 1, absRow)] ?? 0;
    const all = text.split("\n");
    let offset = 0;
    for (let i = 0; i < li; i++) offset += all[i].length + 1;
    const line = all[li] ?? "";
    // 长行会折行:按这一行开头那个字的实际位置滚,让它落在面板上部三分之一
    const at = document.createRange();
    at.setStart(node, offset);
    at.setEnd(node, Math.min(node.textContent!.length, offset + 1));
    const top = at.getBoundingClientRect().top - panelText.getBoundingClientRect().top + panelText.scrollTop;
    panelText.scrollTop = Math.max(0, top - panelText.clientHeight * 0.33);
    // 把按住的那个词先选上,系统的选择柄从这里开始拖
    const { s: rowText, cols } = lineText(term.buffer.active.getLine(absRow));
    let ci = Math.max(0, cols.findIndex((c) => c >= (col ?? 0)));
    const startInLine = line.indexOf(rowText.trimEnd());
    ci += startInLine >= 0 ? startInLine : 0;
    const isWord = (ch: string | undefined) => !!ch && !/\s/.test(ch);
    if (!isWord(line[ci])) return;
    let a = ci, b = ci + 1;
    while (a > 0 && isWord(line[a - 1])) a--;
    while (b < line.length && isWord(line[b])) b++;
    const r = document.createRange();
    r.setStart(node, offset + a);
    r.setEnd(node, offset + b);
    const sel = getSelection()!;
    sel.removeAllRanges();
    sel.addRange(r);
  });
}
function closePanel() {
  panel.hidden = true;
  getSelection()?.removeAllRanges();
  if (focusedBeforePanel) term.focus();
}
// 按钮在可选区域之外的单独一层;用 pointerup 而不是 click:有原生选区时 iOS 会先弹系统菜单、把 click 吞掉
const tapButton = (el: HTMLElement, fn: () => void) => {
  el.addEventListener("pointerdown", (e) => e.preventDefault());
  el.addEventListener("pointerup", (e) => {
    e.preventDefault();
    fn();
  });
};
tapButton($("panel-close"), closePanel);
tapButton($("panel-copy"), async () => {
  const s = getSelection()?.toString() || panelText.textContent || "";
  const how = await copyText(s);
  flashToast(how ? (getSelection()?.toString() ? termT().copiedSel : termT().copiedAll) : termT().copyFail);
  if (how) post({ t: "copied", chars: s.length, how });
});

// 页面被藏起来(切到别的页、App 进后台)就收起键盘;回来时不自动弹
document.addEventListener("visibilitychange", () => {
  if (document.hidden) term.blur();
});

let toastTimer: ReturnType<typeof setTimeout> | undefined;
function flashToast(s: string, ms = 1300) {
  toast.textContent = s;
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (toast.hidden = true), ms);
}

// ───────────── app → 页面 ─────────────

interface Palette { [k: string]: string }
function applyTheme(t: Palette, ui: Palette) {
  const r = document.documentElement.style;
  for (const [k, v] of Object.entries(ui)) r.setProperty(`--${k}`, v);
  for (const [k, v] of Object.entries(t)) r.setProperty(`--term-${k}`, v);
  term.options.theme = {
    background: t.bg,
    foreground: t.fg,
    cursor: t.ai,
    cursorAccent: t.bg,
    selectionBackground: `${t.ai}66`,
    selectionInactiveBackground: `${t.ai}44`,
    black: t.raised, brightBlack: t.dim,
    red: t.danger, brightRed: t.danger,
    green: t.ok, brightGreen: t.ok,
    yellow: t.warn, brightYellow: t.warn,
    blue: t.ai, brightBlue: t.ai,
    // 不用紫:品红映射成偏暖的灰粉
    magenta: "#d69a8f", brightMagenta: "#e0aca2",
    cyan: t.ai, brightCyan: t.ai,
    white: t.fg, brightWhite: "#ffffff",
  };
  // 历史区用同一套调色板(和实时区一致)
  const th = term.options.theme!;
  setPalette([th.black, th.red, th.green, th.yellow, th.blue, th.magenta, th.cyan, th.white, th.brightBlack, th.brightRed, th.brightGreen, th.brightYellow, th.brightBlue, th.brightMagenta, th.brightCyan, th.brightWhite].map((c) => c ?? ""));
  tl.relayout();
}

window.addEventListener("message", (e) => {
  // 只听外层(nsh 的 WebView 宿主)发来的。别的窗口(window.open 拿到本页句柄的网页、把电脑下发的页面嵌进 iframe 的网页)
  // 也能往这里 postMessage,不挡的话 `paste` + `enter` 就能往电脑的终端里打字。原生宿主派发的消息没有 source(null),照收
  if (e.source && e.source !== window.parent) return;
  if (typeof e.data !== "string" || e.data[0] !== "{") return;
  let m: { t: string; [k: string]: unknown };
  try {
    m = JSON.parse(e.data);
  } catch {
    return;
  }
  switch (m.t) {
    case "w":
      term.write(m.d as string);
      break;
    case "lang":
      setTermLang(m.lang);
      break;
    case "theme":
      applyTheme(m.term as Palette, m.ui as Palette);
      break;
    case "mode":
      smart = !!m.smart;
      document.body.classList.toggle("smart", smart);
      scanLinks();
      break;
    case "busy":
      busy = !!m.on;
      document.body.classList.toggle("busy", busy);
      if (!busy) ccAsk.hidden = true;
      break;
    case "paste": {
      // xterm 的 paste():程序开了括号粘贴(?2004)就包上 \e[200~ … \e[201~,换行统一成 \r
      const text = String(m.d ?? "");
      if (text) term.paste(text);
      if (m.enter) send("\r");
      break;
    }
    case "focus":
      term.focus();
      break;
    case "blur":
      term.blur();
      break;
    case "overlay":
      appOverlay = !!m.on;
      break;
    case "tl-init":
      // 先按电脑的尺寸摆好(镜像显示时),再写进画面
      setOwn(m.own, m.cols, m.rows);
      tl.init(m as unknown as Parameters<Timeline["init"]>[0]);
      // 开关条只在时间线模式里有:tl.init 之后才算进了
      renderOwnbar();
      layout();
      break;
    case "tl-live":
      setOwn(m.own, m.cols, m.rows);
      tl.live(m as unknown as Parameters<Timeline["live"]>[0]);
      if (m.d) requestAnimationFrame(revealCursor);
      break;
    case "tl-own-off":
      // 手机这头放了手(锁屏 / 切后台 / 断线重连):开关关掉,回到按电脑的尺寸看(电脑接着会发 own=false 和它的列 × 行)
      if (wantOwn || owned) {
        wantOwn = false;
        owned = false;
        ownbar.dataset.k = "false/false";
        renderOwnbar();
      }
      break;
    case "tl-more":
      tl.more(Number(m.total));
      break;
    case "tl-lines":
      tl.lines(Number(m.from), m.lines as Parameters<Timeline["lines"]>[1]);
      break;
  }
});

// 测量用:在页面里调 __stress(60) 让 app 的假会话按 60 帧/秒整屏重画
(window as unknown as { __stress: (fps: number) => void }).__stress = (fps) => post({ t: "stress", fps });
// 测试脚本读状态用
(window as unknown as { __debug: object }).__debug = {
  info: () => ({
    renderer,
    cols: term.cols,
    rows: term.rows,
    font: term.options.fontSize,
    viewportY: term.buffer.active.viewportY,
    baseY: term.buffer.active.baseY,
    alt: term.buffer.active.type === "alternate",
    mouse: term.modes.mouseTrackingMode,
    bracketedPaste: term.modes.bracketedPasteMode,
    focused: document.activeElement === term.textarea,
    panel: !panel.hidden,
    panelSelection: getSelection()?.toString() ?? "",
    panelScrollTop: panelText.scrollTop,
    ctrl: ctrlArmed,
    busy,
    smart,
    mirror,
    mirrorZoom,
    owned,
    wantOwn,
    ownbar: ownbar.hidden ? "" : ownbar.textContent,
    scrollW: scroller.scrollWidth,
    clientW: scroller.clientWidth,
  }),
  hits: () => {
    const c = cellSize();
    return hits.map((h) => ({ path: h.path, line: h.line, x: c.x + (h.col + h.len / 2) * c.w, y: c.y + (h.row + 0.5) * c.h }));
  },
  cell: cellSize,
  useDom: () => {
    glAddon?.dispose();
    renderer = "dom";
  },
  sent: () => sentLog.splice(0),
  tl: () => tl.debug(),
  scroller: () => ({ top: scroller.scrollTop, height: scroller.scrollHeight, client: scroller.clientHeight }),
  screenRow: (r: number) => lineText(term.buffer.active.getLine(term.buffer.active.viewportY + r)).s,
  setFont,
};

layout();
post({ t: "ready", renderer });
