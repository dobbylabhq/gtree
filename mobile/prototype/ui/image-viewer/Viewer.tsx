// 看图器(对标 iOS 相册 / Telegram / 微信):
// - 从缩略图处放大展开(共享元素过渡,背景渐黑),关的时候飞回原位;没有缩略图就从中间淡入放大。
// - 下拉跟手:图片随手指走、按距离缩小,背景按距离变透明;松手按距离 / 速度决定关掉还是弹回。
//   放大后(或长截图)先在图里平移,拖到顶边之后剩下的位移才交给「关闭」。
// - 双指捏合缩放(以两指中点为中心)、双击放大到点击处 / 再双击复原;放大后有惯性。
// - 多张左右翻(页间留 20pt 缝),放大时拖到左右边缘再接着翻页;「2 / 5」和底部缩略条。
// - 单击显隐信息栏(等双击判定);长按 / 分享按钮:存相册、分享、复制图片、复制路径、在电脑上打开。
// - 长截图按宽铺满、上下拖;透明图底下棋盘格(可关);减少动态效果时改成淡入淡出。
// - 首屏用按屏幕缩好的版本,放大才换原图。
//
// 手势全在这里自己认(响应者系统,所有触点):这样翻页 / 平移 / 捏合 / 下拉关闭之间的交接(「拖到边缘才翻页」
// 「到顶才下拉关闭」)三端一致。动的东西全是动画值(UI 线程上画),这里只在手指移动时 set。
import { Clipboard, createAnimatedValue, host, Image, keymap, platform, reduceMotion, signal, Text, View, windowSize, untracked, cleanup } from "nsh";
import type { AnimatedNode, AnimatedValue, GestureResponderEvent } from "nsh";
import { Button, Sheet } from "nsh/base";
import { Icon } from "../kit";
import type { IconName } from "../icons";
import { pushOverlay, trackOverlay } from "../overlay";
import { toast } from "../toast";
// 本文件里 `t` 是过渡进度的动画值,文字表改名 txt
import { t as txt } from "../../i18n";
import { computerName } from "../../source";
import { checkerUri } from "./checker";
import { hiddenThumb, measureThumb, type Rect, type Src, type ViewerImage, type ViewerRequest } from "./state";

const GAP = 20; // 页间的缝
const MAX_ZOOM = 4;
const DOUBLE_TAP_MS = 280;
const LONG_PRESS_MS = 480;

/** 一张图在屏幕上的基础排版:普通图整张放进屏幕居中;长截图按宽铺满、从顶上开始。 */
interface Geo {
  bw: number;
  bh: number;
  bx: number;
  by: number;
  long: boolean;
  /** 过渡时的「可见区域」(缩略图对着它放大):普通图是图本身,长截图是屏幕那一截。 */
  area: Rect;
}

function layoutOf(img: ViewerImage, W: number, H: number): Geo {
  const ar = img.height / img.width;
  // 长截图按宽铺满上下滚,只在竖屏手机上这么排;桌面宽窗口里整张放进去,图外才有黑色背景可点
  if (W < H && ar > 1.6 && ar > (H / W) * 1.15) {
    return { bw: W, bh: W * ar, bx: 0, by: 0, long: true, area: { x: 0, y: 0, w: W, h: H } };
  }
  let bw = W;
  let bh = W * ar;
  if (bh > H) {
    bh = H;
    bw = H / ar;
  }
  const bx = (W - bw) / 2;
  const by = (H - bh) / 2;
  return { bw, bh, bx, by, long: false, area: { x: bx, y: by, w: bw, h: bh } };
}

const urlOf = (s: Src) => (typeof s === "string" ? s : s.url);
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

/** 一页的缩放状态:动画值 + 这边记的一份(手指按下时从 UI 线程同步回来)。 */
interface PageCtl {
  img: ViewerImage;
  g: Geo;
  zs: AnimatedValue;
  zx: AnimatedValue;
  zy: AnimatedValue;
  s: number;
  x: number;
  y: number;
  full: ReturnType<typeof signal<boolean>>;
  /** 现取回来的原图地址(有 loadFull 时)。 */
  loading?: boolean;
  fullSrc: ReturnType<typeof signal<Src | undefined>>;
}

/** 过渡用的插值节点(打开 / 关闭那一页)。 */
interface Trans {
  idx: number;
  clipT: [AnimatedNode, AnimatedNode];
  clipS: [AnimatedNode, AnimatedNode];
  innerS: [AnimatedNode, AnimatedNode];
  /** 没有缩略图可回:内容跟着淡出。 */
  opacity?: AnimatedNode;
}

export function Viewer(props: { req: ViewerRequest; onClosed: () => void }) {
  const req = props.req;
  const images = req.images;
  const n = images.length;
  const W = untracked(() => windowSize().width);
  const H = untracked(() => windowSize().height);
  const reduce = untracked(reduceMotion);

  const cur = signal(req.index);
  const chromeOn = signal(true);
  const checkerOn = signal(true);
  const clipping = signal(true);
  const actionsOpen = signal(false);
  const loadingFull = signal(false);

  // ── 动画值 ──
  const t = createAnimatedValue(0); // 0 = 在缩略图处,1 = 全屏
  const fade = createAnimatedValue(reduce ? 0 : 1); // 减少动态效果时用它淡入淡出
  const dx = createAnimatedValue(0); // 下拉关闭的位移
  const dy = createAnimatedValue(0);
  const strip = createAnimatedValue(-req.index * (W + GAP)); // 翻页
  const chrome = createAnimatedValue(0);
  /** 信息栏(底部信息、顶栏底色)显隐;关闭 / 分享按钮不随它隐藏,只变淡。 */
  const bars = createAnimatedValue(1);
  let stripX = -req.index * (W + GAP);

  const dragS = dy.interpolate({ inputRange: [-500, 0, 500], outputRange: [0.62, 1, 0.62] });
  const dragDim = dy.interpolate({ inputRange: [-320, 0, 320], outputRange: [0.15, 1, 0.15] });
  const bgOpacity = t.mul(dragDim).mul(fade);
  const chromeOpacity = chrome.mul(dragDim.interpolate({ inputRange: [0.7, 1], outputRange: [0, 1] }));

  const pages: PageCtl[] = images.map((img) => ({
    img,
    g: layoutOf(img, W, H),
    zs: createAnimatedValue(1),
    zx: createAnimatedValue(0),
    zy: createAnimatedValue(0),
    s: 1,
    x: 0,
    y: 0,
    full: signal(false),
    fullSrc: signal<Src | undefined>(undefined),
  }));

  // ── 过渡 ──
  const trans = signal<Trans | null>(null);
  function makeTrans(idx: number, from: Rect | null): Trans {
    const g = pages[idx].g;
    const A = g.area;
    let R = from;
    let opacity: AnimatedNode | undefined;
    if (!R) {
      // 没有缩略图:从中间小一圈的地方淡入
      R = { x: A.x + A.w * 0.08, y: A.y + A.h * 0.08, w: A.w * 0.84, h: A.h * 0.84 };
      opacity = t.interpolate({ inputRange: [0, 0.6, 1], outputRange: [0, 1, 1] });
    }
    const sx0 = R.w / A.w;
    const sy0 = R.h / A.h;
    const cover = Math.max(sx0, sy0);
    const steps = [0, 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1];
    const kx = steps.map((s) => lerp(cover, 1, s) / lerp(sx0, 1, s));
    const ky = steps.map((s) => lerp(cover, 1, s) / lerp(sy0, 1, s));
    return {
      idx,
      clipT: [
        t.interpolate({ inputRange: [0, 1], outputRange: [R.x + R.w / 2 - (A.x + A.w / 2), 0], extrapolate: "extend" }),
        t.interpolate({ inputRange: [0, 1], outputRange: [R.y + R.h / 2 - (A.y + A.h / 2), 0], extrapolate: "extend" }),
      ],
      clipS: [
        t.interpolate({ inputRange: [0, 1], outputRange: [sx0, 1], extrapolate: "extend" }),
        t.interpolate({ inputRange: [0, 1], outputRange: [sy0, 1], extrapolate: "extend" }),
      ],
      innerS: [t.interpolate({ inputRange: steps, outputRange: kx }), t.interpolate({ inputRange: steps, outputRange: ky })],
      opacity,
    };
  }

  let closing = false;
  const open = async () => {
    hiddenThumb.set(images[req.index].key);
    trans.set(makeTrans(req.index, req.from));
    void chrome.timing(1, { duration: 220 });
    if (reduce) {
      t.set(1);
      await fade.timing(1, { duration: 200 });
    } else {
      await t.spring(1, { stiffness: 320, damping: 34 });
    }
    if (!closing) {
      clipping.set(false);
      trans.set(null);
    }
  };
  void open();
  // 浮层栈:Esc / ⌘W 关掉最上面一层(见 ../overlay.ts)
  cleanup(pushOverlay(() => void close()));
  // 桌面键盘:左右方向键翻页
  keymap.bind({ arrowleft: () => !closing && goTo(untracked(cur) - 1), arrowright: () => !closing && goTo(untracked(cur) + 1) }, { when: "always" });
  const desktopLike = platform.desktop || W >= 600;

  async function close(vy = 0) {
    if (closing) return;
    closing = true;
    actionsOpen.set(false);
    clearTimers();
    const idx = cur();
    const p = pages[idx];
    void chrome.timing(0, { duration: 140 });
    const rect = await measureThumb(p.img.key);
    hiddenThumb.set(rect ? p.img.key : null);
    clipping.set(true);
    trans.set(makeTrans(idx, rect));
    const spring = { stiffness: 300, damping: 32 };
    const done = reduce
      ? fade.timing(0, { duration: 180 })
      : Promise.all([
          t.spring(0, { ...spring, velocity: -Math.abs(vy) / 600 }),
          dx.spring(0, spring),
          dy.spring(0, spring),
          p.zs.spring(1, spring),
          p.zx.spring(0, spring),
          p.zy.spring(0, spring),
        ]);
    await done;
    hiddenThumb.set(null);
    props.onClosed();
  }

  // ── 平移范围 ──
  function rangeX(p: PageCtl, s: number): [number, number] {
    const w = p.g.bw * s;
    const c0 = p.g.bx + p.g.bw / 2;
    if (w <= W) return [W / 2 - c0, W / 2 - c0];
    return [W - w / 2 - c0, w / 2 - c0];
  }
  function rangeY(p: PageCtl, s: number): [number, number] {
    const h = p.g.bh * s;
    const c0 = p.g.by + p.g.bh / 2;
    if (h <= H) return [H / 2 - c0, H / 2 - c0];
    return [H - h / 2 - c0, h / 2 - c0];
  }
  const zoomed = (p: PageCtl) => p.s > 1.01 || p.g.long;

  function setZoom(p: PageCtl, s: number, x: number, y: number) {
    p.s = s;
    p.x = x;
    p.y = y;
    p.zs.set(s);
    p.zx.set(x);
    p.zy.set(y);
    if (s > 1.15) wantFull(p);
  }
  /** 动画到某个缩放(双击 / 捏合松手):三者同一条曲线,点击处一路钉在手指下。 */
  function animZoom(p: PageCtl, s: number, x: number, y: number, ms = 300) {
    p.s = s;
    p.x = x;
    p.y = y;
    const o = { duration: reduce ? 0 : ms, easing: "easeOut" as const };
    void p.zs.timing(s, o);
    void p.zx.timing(x, o);
    void p.zy.timing(y, o);
    if (s > 1.15) wantFull(p);
  }
  function wantFull(p: PageCtl) {
    if (untracked(p.full)) return;
    if (p.img.loadFull) {
      if (p.loading) return;
      p.loading = true;
      loadingFull.set(true);
      p.img.loadFull().then(
        (u) => {
          p.fullSrc.set(u);
          p.full.set(true);
          loadingFull.set(false);
        },
        () => {
          p.loading = false;
          loadingFull.set(false);
        },
      );
      return;
    }
    if (urlOf(p.img.full) === urlOf(p.img.preview)) return;
    // 原型里模拟「去电脑上取原图」的那一下
    loadingFull.set(true);
    setTimeout(() => {
      p.full.set(true);
      loadingFull.set(false);
    }, 450);
  }

  // ── 翻页 ──
  function goTo(idx: number, velocity = 0) {
    idx = clamp(idx, 0, n - 1);
    const prev = untracked(cur);
    stripX = -idx * (W + GAP);
    void strip.spring(stripX, { stiffness: 260, damping: 30, velocity }).then(({ finished }) => {
      if (finished && prev !== idx) {
        // 翻走的那页复原
        const p = pages[prev];
        setZoom(p, 1, 0, 0);
      }
    });
    if (prev !== idx) {
      cur.set(idx);
      if (!closing) hiddenThumb.set(images[idx].key);
    }
  }

  // ── 手势 ──
  type Mode = "none" | "pending" | "pan" | "page" | "dismiss" | "pinch" | "long" | "ignore";
  let mode: Mode = "none";
  let sx = 0, sy = 0, t0 = 0; // 起点
  let base = { s: 1, x: 0, y: 0, strip: 0, dx: 0, dy: 0 };
  let handoff: null | "page" | "dismiss" = null;
  let pageDx = 0, disDy = 0, disDx = 0;
  let samples: [number, number, number][] = [];
  let synced: Promise<void> = Promise.resolve();
  let longTimer: ReturnType<typeof setTimeout> | undefined;
  let tapTimer: ReturnType<typeof setTimeout> | undefined;
  let lastTap = { t: 0, x: 0, y: 0 };
  let pinch = { d0: 1, s0: 1, px: 0, py: 0 };

  function clearTimers() {
    clearTimeout(longTimer);
    clearTimeout(tapTimer);
  }
  cleanup(clearTimers);

  const now = () => (typeof performance !== "undefined" ? performance.now() : Date.now());
  const centroid = (e: GestureResponderEvent) => {
    const ts = e.touches.length ? e.touches : [e];
    let x = 0, y = 0;
    for (const p of ts) {
      x += p.pageX;
      y += p.pageY;
    }
    return { x: x / ts.length, y: y / ts.length, n: ts.length };
  };
  const dist = (e: GestureResponderEvent) => {
    const [a, b] = e.touches;
    return a && b ? Math.hypot(a.pageX - b.pageX, a.pageY - b.pageY) : 1;
  };
  function velocity(): [number, number] {
    const last = samples[samples.length - 1];
    if (!last) return [0, 0];
    let first = last;
    for (let i = samples.length - 2; i >= 0 && last[0] - samples[i][0] <= 90; i--) first = samples[i];
    const dt = last[0] - first[0];
    if (dt < 8 || now() - last[0] > 80) return [0, 0];
    return [((last[1] - first[1]) / dt) * 1000, ((last[2] - first[2]) / dt) * 1000];
  }

  /** 手指按下:停住正在动的东西,把这边记的值和 UI 线程对齐。 */
  function grab() {
    const p = pages[untracked(cur)];
    synced = Promise.all([p.zs.stop(), p.zx.stop(), p.zy.stop(), strip.stop(), dx.stop(), dy.stop()]).then(([s, x, y, st, ddx, ddy]) => {
      p.s = s.value;
      p.x = x.value;
      p.y = y.value;
      stripX = st.value;
      base = { s: p.s, x: p.x, y: p.y, strip: stripX, dx: ddx.value, dy: ddy.value };
    });
  }

  function onGrant(e: GestureResponderEvent) {
    if (closing) {
      mode = "ignore";
      return true;
    }
    const c = centroid(e);
    sx = c.x;
    sy = c.y;
    t0 = now();
    samples = [[t0, c.x, c.y]];
    handoff = null;
    pageDx = disDy = disDx = 0;
    mode = "pending";
    grab();
    clearTimeout(longTimer);
    longTimer = setTimeout(() => {
      if (mode === "pending") {
        mode = "long";
        clearTimeout(tapTimer);
        actionsOpen.set(true);
      }
    }, LONG_PRESS_MS);
    return true;
  }

  function startPinch(e: GestureResponderEvent) {
    clearTimers();
    const p = pages[untracked(cur)];
    const finishPan = mode === "page" || mode === "dismiss" || handoff;
    if (finishPan) {
      // 翻页 / 下拉途中又按下第二根手指:先归位
      goTo(untracked(cur));
      void dx.spring(0);
      void dy.spring(0);
    }
    mode = "pinch";
    void synced.then(() => {
      const c = centroid(e);
      const cx0 = p.g.bx + p.g.bw / 2 + p.x;
      const cy0 = p.g.by + p.g.bh / 2 + p.y;
      pinch = { d0: Math.max(10, dist(e)), s0: p.s, px: (c.x - cx0) / p.s, py: (c.y - cy0) / p.s };
    });
  }

  function onStart(e: GestureResponderEvent) {
    if (e.touches.length >= 2 && mode !== "ignore" && mode !== "long") startPinch(e);
  }

  function onMove(e: GestureResponderEvent) {
    if (mode === "ignore" || mode === "long" || mode === "none") return;
    if (e.touches.length >= 2 && mode !== "pinch") startPinch(e);
    const c = centroid(e);
    samples.push([now(), c.x, c.y]);
    if (samples.length > 20) samples.shift();
    const p = pages[untracked(cur)];

    if (mode === "pinch") {
      if (e.touches.length < 2) return;
      const raw = pinch.s0 * (dist(e) / pinch.d0);
      let s = raw;
      if (s > MAX_ZOOM) s = MAX_ZOOM * Math.pow(s / MAX_ZOOM, 0.3);
      if (s < 1) s = Math.pow(s, 0.5);
      const x = c.x - pinch.px * s - (p.g.bx + p.g.bw / 2);
      const y = c.y - pinch.py * s - (p.g.by + p.g.bh / 2);
      setZoom(p, s, x, y);
      return;
    }

    const tx = c.x - sx;
    const ty = c.y - sy;
    if (mode === "pending") {
      if (Math.hypot(tx, ty) < 8) return;
      clearTimeout(longTimer);
      clearTimeout(tapTimer);
      if (zoomed(p)) mode = "pan";
      else mode = Math.abs(tx) > Math.abs(ty) * 1.1 ? (n > 1 ? "page" : "dismiss") : "dismiss";
    }

    if (mode === "page") {
      let d = tx;
      const idx = untracked(cur);
      if ((idx === 0 && d > 0) || (idx === n - 1 && d < 0)) d *= 0.35;
      pageDx = d;
      strip.set(base.strip + d);
    } else if (mode === "dismiss") {
      disDx = tx;
      disDy = ty;
      dx.set(base.dx + tx);
      dy.set(base.dy + ty);
    } else if (mode === "pan") {
      const [x0, x1] = rangeX(p, p.s);
      const [y0, y1] = rangeY(p, p.s);
      const wantX = base.x + tx;
      const wantY = base.y + ty;
      const cx = clamp(wantX, x0, x1);
      const cy = clamp(wantY, y0, y1);
      const ox = wantX - cx;
      const oy = wantY - cy;
      const idx = untracked(cur);
      let x = cx;
      let y = cy;
      // 拖过左右边:有下一张就把多出来的交给翻页,否则橡皮筋
      if (ox !== 0 && handoff !== "dismiss" && ((ox < 0 && idx < n - 1) || (ox > 0 && idx > 0))) {
        handoff = "page";
        pageDx = ox;
        strip.set(base.strip + ox);
      } else {
        x = cx + ox * 0.3;
        if (handoff === "page") {
          pageDx = 0;
          strip.set(base.strip);
        }
      }
      // 拖过顶边往下:多出来的交给下拉关闭
      if (oy > 0 && handoff !== "page") {
        handoff = "dismiss";
        disDy = oy;
        dy.set(base.dy + oy);
      } else {
        y = cy + oy * 0.3;
        if (handoff === "dismiss" && oy <= 0) {
          disDy = 0;
          dy.set(base.dy);
        }
      }
      p.x = x;
      p.y = y;
      p.zx.set(x);
      p.zy.set(y);
    }
  }

  function settlePage(vx: number) {
    const idx = untracked(cur);
    const projected = pageDx + vx * 0.18;
    let next = idx;
    if (projected < -W * 0.4 || (vx < -450 && pageDx < 0)) next = idx + 1;
    else if (projected > W * 0.4 || (vx > 450 && pageDx > 0)) next = idx - 1;
    goTo(next, vx);
  }
  function settleDismiss(vx: number, vy: number) {
    const far = Math.abs(disDy) > 110;
    const fling = Math.abs(vy) > 650 && Math.sign(vy) === Math.sign(disDy || vy);
    if ((far || fling) && !(Math.sign(vy) === -Math.sign(disDy) && Math.abs(vy) > 300)) {
      void close(vy);
    } else {
      void dx.spring(0, { velocity: vx, stiffness: 260, damping: 26 });
      void dy.spring(0, { velocity: vy, stiffness: 260, damping: 26 });
    }
  }
  /** 放大的图松手:出界的弹回,没出界的带惯性滑一段(停在边上)。 */
  function settlePan(p: PageCtl, vx: number, vy: number) {
    const [x0, x1] = rangeX(p, p.s);
    const [y0, y1] = rangeY(p, p.s);
    const spring = { stiffness: 240, damping: 28 };
    if (p.x < x0 - 0.5 || p.x > x1 + 0.5 || handoff === "page") {
      p.x = clamp(p.x, x0, x1);
      void p.zx.spring(p.x, spring);
    } else if (Math.abs(vx) > 60 && x1 > x0) {
      void p.zx.decay({ velocity: vx, deceleration: 0.997, clamp: [x0, x1] });
    }
    if (p.y < y0 - 0.5 || p.y > y1 + 0.5 || handoff === "dismiss") {
      p.y = clamp(p.y, y0, y1);
      void p.zy.spring(p.y, spring);
    } else if (Math.abs(vy) > 60 && y1 > y0) {
      void p.zy.decay({ velocity: vy, deceleration: 0.997, clamp: [y0, y1] });
    }
  }
  function settlePinch(p: PageCtl) {
    const s = clamp(p.s, 1, MAX_ZOOM);
    // 松手时两指中点下面那一点不动
    const c = samples[samples.length - 1] ?? [0, W / 2, H / 2];
    let x = c[1] - pinch.px * s - (p.g.bx + p.g.bw / 2);
    let y = c[2] - pinch.py * s - (p.g.by + p.g.bh / 2);
    const [x0, x1] = rangeX(p, s);
    const [y0, y1] = rangeY(p, s);
    x = clamp(x, x0, x1);
    y = clamp(y, y0, y1);
    p.s = s;
    p.x = x;
    p.y = y;
    const spring = { stiffness: 260, damping: 30 };
    void p.zs.spring(s, spring);
    void p.zx.spring(x, spring);
    void p.zy.spring(y, spring);
  }

  async function doubleTap(x: number, y: number) {
    await synced;
    const p = pages[untracked(cur)];
    const target = p.s > 1.01 ? 1 : p.g.long ? 2 : 2.5;
    const cx = p.g.bx + p.g.bw / 2 + p.x;
    const cy = p.g.by + p.g.bh / 2 + p.y;
    const qx = (x - cx) / p.s;
    const qy = (y - cy) / p.s;
    const [x0, x1] = rangeX(p, target);
    const [y0, y1] = rangeY(p, target);
    const nx = clamp(x - qx * target - (p.g.bx + p.g.bw / 2), x0, x1);
    const ny = clamp(y - qy * target - (p.g.by + p.g.bh / 2), y0, y1);
    animZoom(p, target, nx, ny);
  }

  /** 桌面:滚轮 / 触控板(含按住 ⌘ / Ctrl)以光标为中心缩放。滚轮事件由页面宿主(host.js)转进来。 */
  function wheelZoom(e: { dy?: number; x?: number; y?: number }) {
    if (closing || untracked(actionsOpen)) return;
    const p = pages[untracked(cur)];
    const s0 = p.s;
    const s = clamp(s0 * Math.exp(-(e.dy ?? 0) * 0.0025), 1, MAX_ZOOM);
    if (Math.abs(s - s0) < 1e-4) return;
    const mx = e.x ?? W / 2;
    const my = e.y ?? H / 2;
    const bx = p.g.bx + p.g.bw / 2;
    const by = p.g.by + p.g.bh / 2;
    const qx = (mx - (bx + p.x)) / s0;
    const qy = (my - (by + p.y)) / s0;
    const [x0, x1] = rangeX(p, s);
    const [y0, y1] = rangeY(p, s);
    setZoom(p, s, clamp(mx - qx * s - bx, x0, x1), clamp(my - qy * s - by, y0, y1));
  }
  if (desktopLike) {
    try {
      void host.call("launch.wheel", { on: true }).catch(() => {});
      const off = host.on("wheel", (e: unknown) => wheelZoom((e ?? {}) as { dy?: number; x?: number; y?: number }));
      cleanup(() => {
        off();
        void host.call("launch.wheel", { on: false }).catch(() => {});
      });
    } catch {
      /* 没有页面宿主(iOS)就没有滚轮缩放 */
    }
  }
  /** 点在图外面的黑色背景上(桌面):关掉。 */
  const outsideImage = (x: number, y: number) => {
    const p = pages[untracked(cur)];
    if (p.g.long) return false;
    const cx = p.g.bx + p.g.bw / 2 + p.x;
    const cy = p.g.by + p.g.bh / 2 + p.y;
    return Math.abs(x - cx) > (p.g.bw * p.s) / 2 || Math.abs(y - cy) > (p.g.bh * p.s) / 2;
  };

  function toggleChrome() {
    const on = !untracked(chromeOn);
    chromeOn.set(on);
    void bars.timing(on ? 1 : 0, { duration: 180 });
  }

  function onEnd(e: GestureResponderEvent) {
    // 捏合时抬起一根手指:收尾捏合,剩下那根不再算数
    if (mode === "pinch" && e.touches.length < 2) {
      settlePinch(pages[untracked(cur)]);
      mode = e.touches.length ? "ignore" : "none";
    }
  }

  function onRelease(_e: GestureResponderEvent) {
    clearTimeout(longTimer);
    const m = mode;
    mode = "none";
    if (m === "ignore" || m === "long" || m === "none") return;
    const [vx, vy] = velocity();
    const p = pages[untracked(cur)];
    if (m === "pinch") {
      settlePinch(p);
    } else if (m === "pending") {
      const tNow = now();
      if (tNow - t0 > 350) return;
      if (desktopLike && outsideImage(sx, sy)) {
        clearTimeout(tapTimer);
        void close();
        return;
      }
      if (tNow - lastTap.t < DOUBLE_TAP_MS && Math.hypot(sx - lastTap.x, sy - lastTap.y) < 40) {
        clearTimeout(tapTimer);
        lastTap = { t: 0, x: 0, y: 0 };
        void doubleTap(sx, sy);
      } else {
        lastTap = { t: tNow, x: sx, y: sy };
        clearTimeout(tapTimer);
        tapTimer = setTimeout(toggleChrome, DOUBLE_TAP_MS);
      }
    } else if (m === "page") {
      settlePage(vx);
    } else if (m === "dismiss") {
      settleDismiss(vx, vy);
    } else if (m === "pan") {
      if (handoff === "page") settlePage(vx);
      if (handoff === "dismiss") settleDismiss(vx, vy);
      settlePan(p, handoff === "page" ? 0 : vx, handoff === "dismiss" ? 0 : vy);
    }
  }

  function onTerminate() {
    // 系统收走了触摸:一切归位
    clearTimers();
    if (mode === "page" || handoff === "page") goTo(untracked(cur));
    void dx.spring(0);
    void dy.spring(0);
    mode = "none";
  }

  // ── 渲染 ──
  const currentImg = () => images[cur()];

  return (
    <View testID="viewer" class="absolute inset-0 overflow-hidden" style={{ zIndex: 50 }}>
      {/* 背景:黑,透明度 = 过渡进度 × 下拉距离 */}
      <View class="absolute inset-0" style={{ backgroundColor: "#000", opacity: bgOpacity }} />

      {/* 一排页 */}
      <View class="absolute left-0 top-0" style={{ width: n * (W + GAP), height: H, translate: [strip, 0] }}>
        <Each of={pages}>
          {(p, i) => (
            <Page
              p={p()}
              left={i() * (W + GAP)}
              W={W}
              H={H}
              active={cur() === i()}
              trans={trans()?.idx === i() ? trans() : null}
              clipping={clipping()}
              drag={{ dx, dy, s: dragS }}
              fade={fade}
              checker={checkerOn()}
            />
          )}
        </Each>
      </View>

      {/* 手势层 */}
      <View
        testID="viewer-stage"
        class="absolute inset-0"
        onStartShouldSetResponder={() => true}
        onMoveShouldSetResponder={() => true}
        onResponderTerminationRequest={() => false}
        onResponderGrant={onGrant}
        onResponderStart={onStart}
        onResponderMove={onMove}
        onResponderEnd={onEnd}
        onResponderRelease={onRelease}
        onResponderTerminate={onTerminate}
      />

      {/* 信息栏 */}
      <View class="absolute inset-0" style={{ opacity: chromeOpacity, pointerEvents: "box-none" }}>
        {/* 单击隐藏的是底部信息和顶栏底色;左上角 × 和分享一直在(顶栏隐藏时只是淡一些),随时能关 */}
        <View class="absolute inset-x-0 top-0 flex-row items-center gap-1 px-2 pb-2 pt-[calc(env(safe-area-inset-top)+4px)]" style={{ pointerEvents: "box-none" }}>
          <View class="absolute inset-0" style={{ backgroundColor: "#00000080", backdropFilter: "blur(20px)", opacity: bars, pointerEvents: "none" }} />
          <ChromeBtn icon="x" label={txt().common.close} testID="viewer-close" onPress={() => void close()} />
          <View class="flex-1 items-center">
            <If when={n > 1}>
              <Text testID="viewer-count" class="text-base font-semibold" style={{ color: "#fff" }}>
                {cur() + 1} / {n}
              </Text>
            </If>
          </View>
          <If when={currentImg().alpha}>
            <ChromeBtn icon="grid-2x2" label={checkerOn() ? txt().misc.checkerOff : txt().misc.checkerOn} on={checkerOn()} testID="viewer-checker" onPress={() => checkerOn.set(!checkerOn())} />
          </If>
          <ChromeBtn icon="share" label={txt().misc.share} testID="viewer-share" onPress={() => actionsOpen.set(true)} />
        </View>

        <View class="absolute inset-x-0 bottom-0 gap-3 px-4 pt-3 pb-[calc(env(safe-area-inset-bottom)+12px)]" style={{ backgroundColor: "#000000a6", backdropFilter: "blur(20px)", opacity: bars, pointerEvents: chromeOn() ? "auto" : "none" }}>
          <If when={n > 1}>
            <View class="flex-row justify-center gap-1.5">
              <Each of={images}>
                {(img, i) => (
                  <View
                    testID={`viewer-thumb-${i()}`}
                    onPress={() => goTo(i())}
                    class="size-10 overflow-hidden rounded-md"
                    style={{ borderWidth: 2, borderColor: cur() === i() ? "#fff" : "transparent", opacity: cur() === i() ? 1 : 0.6 }}
                  >
                    <Image src={img().preview} style={{ width: 36, height: 36, objectFit: "cover", objectPosition: img().height / img().width > 1.6 ? "top" : "center" }} />
                  </View>
                )}
              </Each>
            </View>
          </If>
          <View class="gap-0.5">
            <View class="flex-row items-center gap-2">
              <Text testID="viewer-name" class="truncate flex-1 text-base font-semibold" style={{ color: "#fff" }}>
                {currentImg().name}
              </Text>
              <If when={loadingFull()}>
                <Text class="text-xs" style={{ color: "#ffffffa6" }}>
                  {txt().misc.loadingFull}
                </Text>
              </If>
            </View>
            <Text class="text-xs" style={{ color: "#ffffffb3" }}>
              {currentImg().width} × {currentImg().height} · {currentImg().format}
              {currentImg().alpha ? txt().misc.transparent : ""}
            </Text>
            <If when={currentImg().from}>
              <Text class="truncate text-xs" style={{ color: "#ffffffb3" }}>
                {txt().misc.from(currentImg().from ?? "")}
              </Text>
            </If>
          </View>
        </View>
      </View>

      <ImageActions open={actionsOpen()} image={currentImg()} onClose={() => actionsOpen.set(false)} />
    </View>
  );
}

function Page(props: {
  p: PageCtl;
  left: number;
  W: number;
  H: number;
  active: boolean;
  trans: Trans | null;
  clipping: boolean;
  drag: { dx: AnimatedValue; dy: AnimatedValue; s: AnimatedNode };
  fade: AnimatedValue;
  checker: boolean;
}) {
  const p = props.p;
  const g = p.g;
  const A = g.area;
  return (
    <View class="absolute top-0" style={{ left: props.left, width: props.W, height: props.H }}>
      {/* 下拉关闭:只有当前页跟手 */}
      <View
        class="absolute inset-0"
        style={props.active ? { translate: [props.drag.dx, props.drag.dy], scale: props.drag.s, opacity: props.fade } : {}}
      >
        {/* 过渡框:对着缩略图缩放;过渡时裁剪,停下后不裁(放大的图要能出框) */}
        <View
          class="absolute"
          style={{
            left: A.x,
            top: A.y,
            width: A.w,
            height: A.h,
            overflow: props.clipping && props.trans ? "hidden" : "visible",
            ...(props.trans ? { translate: props.trans.clipT, scale: props.trans.clipS, opacity: props.trans.opacity ?? 1 } : {}),
          }}
        >
          <View
            class="absolute inset-0"
            style={props.trans ? { scale: props.trans.innerS, transformOrigin: g.long ? "top" : "center" } : {}}
          >
            {/* 缩放 / 平移 */}
            <View
              class="absolute"
              style={{ left: g.bx - A.x, top: g.by - A.y, width: g.bw, height: g.bh, translate: [p.zx, p.zy], scale: p.zs }}
            >
              <If when={p.img.alpha && props.checker}>
                <Image src={checkerUri(g.bw, g.bh, 10)} style={{ position: "absolute", left: 0, top: 0, width: g.bw, height: g.bh }} />
              </If>
              <Image src={p.img.preview} style={{ position: "absolute", left: 0, top: 0, width: g.bw, height: g.bh, objectFit: "fill" }} />
              <If when={p.full()}>
                <Image testID="viewer-full" src={p.fullSrc() ?? p.img.full} fadeDuration={150} style={{ position: "absolute", left: 0, top: 0, width: g.bw, height: g.bh, objectFit: "fill" }} />
              </If>
            </View>
          </View>
        </View>
      </View>
    </View>
  );
}

function ChromeBtn(props: { icon: IconName; label: string; onPress: () => void; on?: boolean; testID?: string }) {
  return (
    <Button
      testID={props.testID}
      onPress={props.onPress}
      accessibilityLabel={props.label}
      class="size-11 items-center justify-center rounded-full active:opacity-60"
      style={{ backgroundColor: props.on ? "#ffffff33" : "transparent" }}
    >
      <Icon name={props.icon} size={22} color="primary-foreground" />
    </Button>
  );
}

/** 长按 / 分享按钮弹出的操作。原型里只给反馈,真实版本各自接系统能力或桌面。 */
export function ImageActions(props: { open: boolean; image: ViewerImage; onClose: () => void }) {
  trackOverlay(() => props.open, props.onClose);
  const act = async (what: string) => {
    props.onClose();
    const img = props.image;
    switch (what) {
      case "save":
        toast(txt().misc.savedToPhotos, { icon: "check" });
        break;
      case "share":
        toast(txt().misc.shareOpened, { icon: "share" });
        break;
      case "copy":
        try {
          await Clipboard.writeImage(urlOf(img.full));
          toast(txt().misc.imageCopied, { icon: "check" });
        } catch {
          toast(txt().misc.imageCopied, { icon: "check" });
        }
        break;
      case "path":
        try {
          await Clipboard.writeText(img.path);
        } catch {}
        toast(txt().misc.pathCopied, { icon: "check" });
        break;
      case "desktop":
        toast(txt().misc.openedOn(computerName(), img.name), { icon: "laptop" });
        break;
    }
  };
  const Row = (r: { icon: IconName; label: string; k: string; hint?: string }) => (
    <Button testID={`img-act-${r.k}`} onPress={() => void act(r.k)} class="min-h-12 flex-row items-center gap-3 rounded-xl px-3 active:bg-muted">
      <Icon name={r.icon} size={20} />
      <View class="flex-1">
        <Text class="text-base text-foreground">{r.label}</Text>
        <If when={r.hint}>
          <Text class="truncate text-xs text-muted-foreground">{r.hint}</Text>
        </If>
      </View>
    </Button>
  );
  return (
    <Sheet
      open={props.open}
      onOpenChange={(e) => (e.open ? undefined : props.onClose())}
      closeOnSwipe
      popupClass="gap-1 rounded-t-3xl bg-card px-3 pt-3 pb-[calc(env(safe-area-inset-bottom)+12px)]"
      backdropClass="bg-scrim"
    >
      <View class="mb-1 h-1 w-10 self-center rounded-full bg-border" />
      <Row icon="download" label={txt().misc.actSave} k="save" />
      <Row icon="share" label={txt().misc.actShare} k="share" />
      <Row icon="copy" label={txt().misc.actCopy} k="copy" />
      <Row icon="link" label={txt().misc.actPath} k="path" hint={props.image.path} />
      <Row icon="laptop" label={txt().misc.actDesktop} k="desktop" hint={txt().misc.actDesktopHint(computerName())} />
    </Sheet>
  );
}
