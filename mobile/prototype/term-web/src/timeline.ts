// 终端时间线(docs/mobile.md 第八节):xterm 只管底部的实时区(此刻的屏幕,回滚为 0),上面的历史区是 DOM 列表 ——
// 和 xterm 放在同一个原生滚动容器里,往上一滑就无缝进入历史;惯性、跟手都是系统的(WKWebView 的 overflow 滚动就是 UIScrollView),
// 历史是真文字,长按直接用系统选中复制。
//
// 历史按块(256 行)虚拟化:只画看得见的块(上下各多一屏半),没拿到的块先画骨架、向 app 要;块高按实际排版量(长行按手机宽度折行),
// 没量过的按平均估;看得见的区域上面有块变高 / 变矮时补偿 scrollTop,画面不跳。
// 停在底部 = 跟随:告诉电脑推实时变化;往上翻 = 不跟随,电脑只说「多了几行」,这里显示「↓ 新内容」。
import type { Terminal } from "@xterm/xterm";
import { termT } from "./i18n";

export const BLOCK = 256;

/** 一行:[文字, 起点, 长度, 前景, 背景, 标记, 起点, …](起点、长度按 UTF-16)。 */
export type Line = [string, ...number[]];

const FL_BOLD = 1, FL_DIM = 2, FL_ITALIC = 4, FL_UNDERLINE = 8, FL_INVERSE = 16, FL_HIDDEN = 32, FL_STRIKE = 64;

export interface TlInit {
  first: number;
  total: number;
  fps: string[];
  anchors: number[];
  alt: boolean;
  /** 开远程访问之前起的 Claude Code(全屏渲染):翻不到历史,提示重开一个 */
  pre_remote?: boolean;
  tail_from: number;
  tail: Line[];
  d: string;
  shown?: number;
  /** 断线重连 / 换路后的 init(app 那头标的):指纹没变的块留着、滚动位置不动,不闪、不跳回底部 */
  resume?: boolean;
}

export interface TlLive {
  d?: string;
  from?: number;
  add?: Line[];
  total: number;
  fps_from?: number;
  fps?: string[];
  anchors?: number[];
  alt: boolean;
  shown?: number;
}

export interface TimelineDeps {
  term: Terminal;
  scroller: HTMLElement;
  hist: HTMLElement;
  pill: HTMLElement;
  /** 实时区的格子大小(字号、行高跟着 xterm) */
  cell: () => { w: number; h: number };
  post: (m: object) => void;
  /** 进入时间线模式时调一次(页面切换布局、xterm 回滚改 0) */
  onEnter: () => void;
}

/** 调色板:0–15 由主题给,16–255 按 xterm 的公式算。 */
let ansi16: string[] = [];
export function setPalette(p: string[]) {
  ansi16 = p;
  cssCache.clear();
}
function pal(i: number): string {
  if (i < 16) return ansi16[i] ?? "";
  if (i < 232) {
    const n = i - 16;
    const v = (x: number) => (x === 0 ? 0 : 55 + x * 40);
    return `rgb(${v(Math.floor(n / 36))},${v(Math.floor(n / 6) % 6)},${v(n % 6)})`;
  }
  const g = 8 + (i - 232) * 10;
  return `rgb(${g},${g},${g})`;
}
function color(c: number): string {
  if (c < 0) return "";
  if (c >= 0x1000000) return `#${(c & 0xffffff).toString(16).padStart(6, "0")}`;
  return pal(c);
}
const cssCache = new Map<string, string>();
function styleOf(fg: number, bg: number, fl: number): string {
  const k = `${fg},${bg},${fl}`;
  let s = cssCache.get(k);
  if (s !== undefined) return s;
  let f = color(fg), b = color(bg);
  if (fl & FL_INVERSE) {
    [f, b] = [b || "var(--term-bg)", f || "var(--term-fg)"];
  }
  const parts: string[] = [];
  if (f) parts.push(`color:${f}`);
  if (b) parts.push(`background:${b}`);
  if (fl & FL_BOLD) parts.push("font-weight:bold");
  if (fl & FL_ITALIC) parts.push("font-style:italic");
  if (fl & FL_DIM) parts.push("opacity:.6");
  if (fl & FL_HIDDEN) parts.push("visibility:hidden");
  const deco = [fl & FL_UNDERLINE ? "underline" : "", fl & FL_STRIKE ? "line-through" : ""].filter(Boolean);
  if (deco.length) parts.push(`text-decoration:${deco.join(" ")}`);
  s = parts.join(";");
  cssCache.set(k, s);
  return s;
}

// 符号(✻ ⏺ ⎿ 框线以外的那些)在 xterm 里固定占一格(emoji 两格),DOM 里却按字体自己的宽度排,一行就对不齐了:
// 把它们包成定宽的小块。汉字、ASCII、框线字体本身就是整格宽,不用包。
const SYM = /[\u2190-\u23ff\u25a0-\u27bf\u2b00-\u2bff\u{1f000}-\u{1faff}]/u;
const SYM_G = /[\u2190-\u23ff\u25a0-\u27bf\u2b00-\u2bff\u{1f000}-\u{1faff}]/gu;
function appendText(parent: Node, text: string) {
  if (!SYM.test(text)) {
    parent.appendChild(document.createTextNode(text));
    return;
  }
  let at = 0;
  for (const m of text.matchAll(SYM_G)) {
    if (m.index! > at) parent.appendChild(document.createTextNode(text.slice(at, m.index)));
    const i = document.createElement("i");
    i.className = m[0].codePointAt(0)! >= 0x1f000 ? "c2" : "c1";
    i.textContent = m[0];
    parent.appendChild(i);
    at = m.index! + m[0].length;
  }
  if (at < text.length) parent.appendChild(document.createTextNode(text.slice(at)));
}

/** 一行 → DOM。 */
function renderLine(l: Line | undefined): HTMLElement {
  const div = document.createElement("div");
  if (!l) {
    div.className = "skl";
    return div;
  }
  const text = l[0];
  if (l.length === 1) {
    if (text) appendText(div, text);
    else div.textContent = " ";
    return div;
  }
  let at = 0;
  for (let i = 1; i + 4 < l.length; i += 5) {
    const start = l[i] as number, len = l[i + 1] as number;
    if (start > at) appendText(div, text.slice(at, start));
    const sp = document.createElement("span");
    appendText(sp, text.slice(start, start + len));
    sp.style.cssText = styleOf(l[i + 2] as number, l[i + 3] as number, l[i + 4] as number);
    div.appendChild(sp);
    at = start + len;
  }
  if (at < text.length) appendText(div, text.slice(at));
  if (!text) div.textContent = " ";
  return div;
}

export function lineText(l: Line | undefined): string {
  return l ? l[0] : "";
}

export class Timeline {
  on = false;
  private first = 0;
  private total = 0;
  /** 已满的块的指纹(块号 → fp) */
  private fps = new Map<number, string>();
  anchors: number[] = [];
  private alt = false;
  private preRemote = false;
  /** 拿到的行:块号 → 这块的行(没拿到的是 undefined) */
  private data = new Map<number, (Line | undefined)[]>();
  /** 已经量过的块高 */
  private heights = new Map<number, number>();
  /** 画着的块 */
  private shown = new Map<number, { el: HTMLElement; ver: number }>();
  /** 每块的内容版本(行来了 +1,画着的旧版本要重画) */
  private ver = new Map<number, number>();
  /** 向 app 要了还没回来的(块号 / 段起点),别重复要 */
  private asked = new Set<string>();
  private following = true;
  /** 不跟随期间电脑说一共多少行了 */
  private remoteTotal = 0;
  private queued = false;
  private note: HTMLElement;
  /** 从这一行起的历史此刻也在实时区里(屏幕变高时被拉回去的):先藏起来,不然同一行出现两次 */
  private onScreenFrom = Infinity;

  constructor(private d: TimelineDeps) {
    this.note = document.createElement("div");
    this.note.className = "note";
    this.note.hidden = true;
    d.hist.appendChild(this.note);
    d.scroller.addEventListener("scroll", () => this.onScroll(), { passive: true });
    d.pill.addEventListener("pointerup", (e) => {
      e.preventDefault();
      this.toBottom(true);
    });
  }

  // ───────── 几何 ─────────

  private lastBlock(): number {
    return this.total > 0 ? Math.floor((this.total - 1) / BLOCK) : this.first - 1;
  }
  private blockLines(i: number): number {
    return Math.max(0, Math.min(BLOCK, this.total - i * BLOCK));
  }
  private avgLineH(): number {
    let lines = 0, px = 0;
    for (const [i, h] of this.heights) {
      lines += this.blockLines(i);
      px += h;
    }
    const lh = this.d.cell().h;
    return lines > 0 ? Math.max(lh, px / lines) : lh;
  }
  private heightOf(i: number): number {
    return this.heights.get(i) ?? this.blockLines(i) * this.avgLineH();
  }
  /** 历史区顶上的提示(备用屏时)占的高度 */
  private noteH(): number {
    return this.note.hidden ? 0 : this.note.offsetHeight;
  }
  /** 每块的顶(相对历史区) */
  private tops(): Map<number, number> {
    const m = new Map<number, number>();
    let y = this.noteH();
    for (let i = this.first; i <= this.lastBlock(); i++) {
      m.set(i, y);
      y += this.heightOf(i);
    }
    m.set(this.lastBlock() + 1, y);
    return m;
  }
  private histHeight(): number {
    return this.tops().get(this.lastBlock() + 1) ?? 0;
  }

  // ───────── 从 app 来的 ─────────

  init(m: TlInit) {
    // 重连 / 换路:同一个会话、指纹没变的满块原样留着(DOM、高度都不动),往上翻着的不跳回底部
    const resume = !!m.resume && this.on;
    const keep = new Set<number>();
    if (resume) m.fps.forEach((fp, k) => this.fps.get(m.first + k) === fp && this.data.has(m.first + k) && keep.add(m.first + k));
    const wasFollowing = this.following;
    const top = this.d.scroller.scrollTop;
    if (!this.on) {
      this.on = true;
      this.d.onEnter();
    }
    for (const [i, s] of this.shown) if (!keep.has(i)) (s.el.remove(), this.shown.delete(i));
    for (const i of [...this.data.keys()]) if (!keep.has(i)) this.data.delete(i);
    for (const i of [...this.heights.keys()]) if (!keep.has(i)) this.heights.delete(i);
    for (const i of [...this.ver.keys()]) if (!keep.has(i)) this.ver.delete(i);
    this.asked.clear();
    this.fps.clear();
    this.first = m.first;
    this.total = m.total;
    this.remoteTotal = m.total;
    m.fps.forEach((fp, k) => this.fps.set(m.first + k, fp));
    this.anchors = m.anchors.slice();
    this.preRemote = !!m.pre_remote;
    this.alt = !m.alt;
    this.setAlt(m.alt);
    this.onScreenFrom = m.shown ?? Infinity;
    this.put(m.tail_from, m.tail);
    this.d.term.reset();
    this.d.term.write(m.d);
    if (resume && !wasFollowing) {
      // 往上翻着历史时重连:留在原处(新内容到了照常亮「下面有新内容」)
      this.following = false;
      this.d.scroller.scrollTop = top;
      this.layout(false);
      return;
    }
    this.following = true;
    this.pill(false);
    this.layout(true);
  }

  live(m: TlLive) {
    this.setAlt(m.alt);
    if (m.shown !== undefined) this.setShown(m.shown);
    if (m.fps && m.fps_from !== undefined) m.fps.forEach((fp, k) => this.fps.set(m.fps_from! + k, fp));
    if (m.anchors) for (const a of m.anchors) if (!this.anchors.includes(a)) this.anchors.push(a);
    const grew = m.total !== this.total;
    this.total = Math.max(this.total, m.total);
    this.remoteTotal = this.total;
    if (m.add && m.from !== undefined) this.put(m.from, m.add);
    if (m.d) this.d.term.write(m.d);
    if (grew || m.add) this.layout(this.following);
  }

  more(total: number) {
    this.remoteTotal = total;
    if (!this.following && total > this.total) this.pill(true);
  }

  /** 要来的块 / 段 */
  lines(from: number, lines: Line[]) {
    this.put(from, lines);
    for (let i = Math.floor(from / BLOCK); i <= Math.floor((from + lines.length - 1) / BLOCK); i++) this.asked.delete(`b${i}`);
    this.asked.delete(`r${from}`);
    this.layout(false);
  }

  private put(from: number, lines: Line[]) {
    for (let k = 0; k < lines.length; k++) {
      const n = from + k;
      if (n < this.first * BLOCK) continue;
      const b = Math.floor(n / BLOCK);
      let arr = this.data.get(b);
      if (!arr) this.data.set(b, (arr = []));
      arr[n - b * BLOCK] = lines[k];
      this.ver.set(b, (this.ver.get(b) ?? 0) + 1);
    }
    if (from + lines.length > this.total) this.total = from + lines.length;
  }

  private setShown(n: number) {
    if (n === this.onScreenFrom) return;
    const lo = Math.min(n, this.onScreenFrom), hi = Math.max(n, this.onScreenFrom);
    this.onScreenFrom = n;
    const last = Number.isFinite(hi) ? Math.floor((hi - 1) / BLOCK) : this.lastBlock();
    for (let b = Math.floor(lo / BLOCK); b <= last; b++) this.ver.set(b, (this.ver.get(b) ?? 0) + 1);
    this.layout(this.following);
  }

  private setAlt(alt: boolean) {
    if (alt === this.alt && !this.note.hidden === alt) return;
    this.alt = alt;
    this.note.hidden = !alt;
    this.note.textContent = alt ? (this.preRemote ? termT().notePreRemote : termT().noteAlt) : "";
  }

  /** 换了界面语言:重填顶上的提示。 */
  relang() {
    if (this.alt) this.note.textContent = this.preRemote ? termT().notePreRemote : termT().noteAlt;
  }

  // ───────── 滚动与跟随 ─────────

  private atBottom(): boolean {
    const s = this.d.scroller;
    return s.scrollHeight - s.scrollTop - s.clientHeight < 6;
  }

  toBottom(smooth = false) {
    const s = this.d.scroller;
    if (smooth) s.scrollTo({ top: s.scrollHeight, behavior: "smooth" });
    else s.scrollTop = s.scrollHeight;
  }

  private pill(on: boolean) {
    this.d.pill.hidden = !on;
  }

  private onScroll() {
    const bottom = this.atBottom();
    if (bottom !== this.following) {
      this.following = bottom;
      this.d.post({ t: "tl-follow", on: bottom, have: this.contiguousEnd() });
      if (bottom) this.pill(false);
      else if (this.remoteTotal > this.total) this.pill(true);
    }
    this.schedule();
  }

  /** 手上连续的行到哪一行(从最后一块往前看,第一个缺口之前) */
  private contiguousEnd(): number {
    return this.total;
  }

  private schedule() {
    if (this.queued) return;
    this.queued = true;
    requestAnimationFrame(() => {
      this.queued = false;
      this.layout(false);
    });
  }

  /** 按现在的滚动位置画看得见的块、要没拿到的。`stick`:之后贴到底部。 */
  layout(stick: boolean) {
    if (!this.on) return;
    const s = this.d.scroller;
    const stickNow = stick || (this.following && this.atBottom());
    const tops = this.tops();
    const histH = tops.get(this.lastBlock() + 1) ?? 0;
    this.d.hist.style.height = `${histH}px`;
    // 要贴底的话先滚到底,再算看得见哪些块(不然按顶上的位置算,白要一堆老块)
    if (stickNow) this.toBottom();
    const view0 = s.scrollTop, viewH = s.clientHeight;
    if (viewH === 0) return;
    const margin = viewH * 1.5;
    const want = new Set<number>();
    for (let i = this.first; i <= this.lastBlock(); i++) {
      const t = tops.get(i)!, b = tops.get(i + 1)!;
      if (b >= view0 - margin && t <= view0 + viewH + margin) want.add(i);
    }
    // 不要的拿掉
    for (const [i, sh] of this.shown) {
      if (!want.has(i)) {
        sh.el.remove();
        this.shown.delete(i);
      }
    }
    const needBlocks: number[] = [];
    const needRanges: [number, number][] = [];
    let shift = 0; // 看得见的区域上方块高变化的累计(补偿 scrollTop)
    for (const i of want) {
      const v = this.ver.get(i) ?? 0;
      let sh = this.shown.get(i);
      if (!sh || sh.ver !== v) {
        const el = this.renderBlock(i);
        if (sh) sh.el.replaceWith(el);
        else this.d.hist.appendChild(el);
        sh = { el, ver: v };
        this.shown.set(i, sh);
      }
      sh.el.style.top = `${tops.get(i)}px`;
      const h = sh.el.offsetHeight;
      const old = this.heightOf(i);
      if (Math.abs(h - old) > 0.5) {
        if ((tops.get(i + 1) ?? 0) <= view0) shift += h - old;
        this.heights.set(i, h);
      }
      // 缺的行:满块整块要(能按指纹缓存),没满的那块按段要
      const arr = this.data.get(i);
      const n = this.blockLines(i);
      let missing = !arr;
      if (arr) for (let k = 0; k < n && !missing; k++) if (!arr[k]) missing = true;
      if (missing) {
        if (this.fps.has(i)) {
          if (!this.asked.has(`b${i}`)) {
            this.asked.add(`b${i}`);
            needBlocks.push(i);
          }
        } else {
          const from = i * BLOCK;
          if (!this.asked.has(`r${from}`)) {
            this.asked.add(`r${from}`);
            needRanges.push([from, from + n]);
          }
        }
      }
    }
    if (needBlocks.length || needRanges.length) this.d.post({ t: "tl-need", blocks: needBlocks, ranges: needRanges });
    // 块高量出来以后位置可能变了:重排一次(便宜:只改 top)
    if (shift !== 0 || this.shown.size) {
      const t2 = this.tops();
      for (const [i, sh] of this.shown) sh.el.style.top = `${t2.get(i)}px`;
      this.d.hist.style.height = `${t2.get(this.lastBlock() + 1) ?? 0}px`;
    }
    if (stickNow) this.toBottom();
    else if (shift !== 0) s.scrollTop = view0 + shift;
  }

  private renderBlock(i: number): HTMLElement {
    const el = document.createElement("div");
    el.className = "blk";
    el.dataset.b = String(i);
    const arr = this.data.get(i);
    const n = this.blockLines(i);
    const frag = document.createDocumentFragment();
    for (let k = 0; k < n; k++) {
      const row = renderLine(arr?.[k]);
      if (i * BLOCK + k >= this.onScreenFrom) row.className += " hid";
      frag.appendChild(row);
    }
    el.appendChild(frag);
    return el;
  }

  /** 字号 / 列数变了:块高全部作废重量 */
  relayout() {
    if (!this.on) return;
    this.heights.clear();
    for (const sh of this.shown.values()) sh.el.remove();
    this.shown.clear();
    this.layout(this.following);
  }

  /** 历史区的全部文字(拿到的部分),给「选择文本」面板 */
  text(): string {
    const out: string[] = [];
    for (let i = this.first; i <= this.lastBlock(); i++) {
      const arr = this.data.get(i);
      for (let k = 0; k < this.blockLines(i); k++) out.push(lineText(arr?.[k]));
    }
    return out.join("\n");
  }

  debug() {
    return { on: this.on, first: this.first, total: this.total, following: this.following, shown: [...this.shown.keys()], fps: this.fps.size, histH: this.histHeight() };
  }
}
