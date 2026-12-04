// 终端组件:一个 <WebView html>,里面是 xterm.js(打包在 page.gen.ts 里,离线可用)。
// 以后换实现(原生视图 / canvas)只换这个文件,页面只认下面的 props 和 TerminalConn。
//
// 数据流:
//   conn(桌面那头的 PTY)──输出──▶ 本组件按帧合批(一帧最多一次 postMessage)──▶ 页面 term.write
//   页面 xterm onData / 快捷键条 / 拖动转成的 SGR 滚轮 ──▶ conn.send(真实现里写回桌面的 PTY)
//   页面 fit 量出列 × 行 ──▶ conn.resize(让桌面改 PTY 尺寸;横竖屏切换会重新量)。连电脑时只在打开了「用手机尺寸」才这样
//   (页面消息带 take),默认按电脑的尺寸缩放显示、不改电脑的终端;关掉开关 ──▶ conn.release
import { cleanup, colorScheme, createAnimatedValue, effect, signal, Text, token, untracked, View, WebView, type WebViewRef } from "nsh";
import { lang, t } from "../../i18n";
import { closeTopOverlay } from "../overlay";
import { TERMINAL_PAGE_HTML } from "./page.gen";

/** 一条终端连接(桌面上某个 PTY)。 */
export interface TerminalConn {
  /** 订阅输出(已按 UTF-8 解成字符串的终端字节);接上时先给一整屏快照。返回取消订阅。 */
  subscribe(onOutput: (data: string) => void): () => void;
  /** 用户输入、快捷键、鼠标上报的字节,原样发给桌面。 */
  send(data: string): void;
  /** 页面量出来的终端尺寸:要桌面按它改 PTY 尺寸。 */
  resize(cols: number, rows: number): void;
  /** 不再要手机的尺寸了(关掉「用手机尺寸」):桌面恢复自己的。没有的话忽略。 */
  release?(): void;
  /**
   * 终端时间线(docs/mobile.md 第八节):有就用 —— 历史区由页面按块画、原生滚动,xterm 只管实时区。
   * `listen` 收到的消息(t 是 tl-*)原样转给页面;页面发来的 tl-follow / tl-need 交给 `request`。没有时是老的整屏同步。
   */
  timeline?: {
    listen(cb: (m: { t: string }) => void): () => void;
    request(m: object): void;
  };
}

export interface TerminalInfo {
  renderer: string;
  cols: number;
  rows: number;
}

/** 页面外面能对终端做的事(写一段的文字、收起键盘)。 */
export interface TerminalHandle {
  /** 按括号粘贴写入(程序开了 ?2004 时由 xterm 包上 \e[200~ … \e[201~),`enter` 再回车。 */
  paste(text: string, enter?: boolean): void;
  focus(): void;
  blur(): void;
}

export interface TerminalRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface TerminalProps {
  conn: TerminalConn;
  /** 页面在最前面:不在时收起键盘;回来时不自动弹。 */
  active?: boolean;
  /** agent 在干活:^C 先问一句 / 按住才发。 */
  busy?: boolean;
  /** 点了「写一段」。 */
  onCompose?: () => void;
  handle?: (h: TerminalHandle) => void;
  /** 看懂模式:路径画下划线、能点(点了调 onOpenPath)。原样模式只有终端本身。 */
  smart?: boolean;
  /** rect:路径在屏幕上的位置(看图器从这里放大)。 */
  onOpenPath?: (path: string, line: number | undefined, rect: TerminalRect | null) => void;
  /** 页面起好、尺寸变了时报一下(调试 / 显示用)。 */
  onInfo?: (info: TerminalInfo) => void;
  /** 测量用:页面里调 __stress(fps) 时转给 app。 */
  onStress?: (fps: number) => void;
  onLog?: (msg: string) => void;
  class?: string;
  testID?: string;
}

type PageMsg =
  | { t: "ready"; renderer: string }
  | { t: "in"; d: string }
  | { t: "size"; cols: number; rows: number; font?: number; take?: boolean }
  | { t: "release" }
  | { t: "path"; path: string; line?: number; rect?: TerminalRect }
  | { t: "compose" }
  | { t: "esc" }
  | { t: "copied"; chars: number; how: string }
  | { t: "log"; msg: string }
  | { t: "stress"; fps: number }
  | { t: "tl-follow"; on: boolean; have: number }
  | { t: "tl-need"; blocks: number[]; ranges: [number, number][] };

const TERM_TOKENS = { bg: "term", raised: "term-raised", fg: "term-fg", dim: "term-dim", ai: "term-ai", warn: "term-warn", danger: "term-danger", ok: "term-ok", border: "term-border" } as const;
const UI_TOKENS = ["background", "foreground", "card", "border", "muted", "muted-foreground", "primary", "primary-foreground", "warn"] as const;

export function Terminal(props: TerminalProps) {
  let web: WebViewRef | undefined;
  let ready = false;
  let pending = "";
  let frameQueued = false;
  const info: TerminalInfo = { renderer: "", cols: 0, rows: 0 };
  // WKWebView 在页面画出来之前是白的(深色下一大块白闪):原生盖一层终端底色,页面报 ready 后再淡掉
  const cover = createAnimatedValue(1);
  const covered = signal(true);
  const uncover = () => {
    setTimeout(() => void cover.timing(0, { duration: 160, easing: "easeOut" }).then(() => covered.set(false)), 80);
  };

  const post = (m: object) => web?.postMessage(JSON.stringify(m));
  // 发给页面的终端消息按帧合批;时间线消息和输出保持先后顺序
  let queue: object[] = [];
  const flush = () => {
    frameQueued = false;
    if (!ready) return;
    if (pending) {
      queue.push({ t: "w", d: pending });
      pending = "";
    }
    const q = queue;
    queue = [];
    for (const m of q) post(m);
  };
  const schedule = () => {
    if (!frameQueued) {
      frameQueued = true;
      requestAnimationFrame(flush);
    }
  };
  const onOutput = (d: string) => {
    pending += d;
    schedule();
  };
  const onTimeline = (m: object) => {
    if (pending) {
      queue.push({ t: "w", d: pending });
      pending = "";
    }
    queue.push(m);
    schedule();
  };

  const sendTheme = () => {
    colorScheme(); // 深浅色变了重发
    const tok = (name: string) => String(token(name as Parameters<typeof token>[0]));
    const term: Record<string, string> = {};
    for (const [k, v] of Object.entries(TERM_TOKENS)) term[k] = tok(v);
    const ui: Record<string, string> = {};
    for (const k of UI_TOKENS) ui[k] = tok(k);
    return { t: "theme", term, ui };
  };

  // 连接:组件在就订阅,离开就退订
  const conn = untracked(() => props.conn);
  const off = conn.subscribe(onOutput);
  cleanup(off);
  if (conn.timeline) cleanup(conn.timeline.listen(onTimeline));

  effect(() => {
    const theme = sendTheme();
    if (ready) post(theme);
  });
  effect(() => {
    // 界面语言(设置里换了也跟着变)
    const l = lang();
    if (ready) post({ t: "lang", lang: l });
  });
  effect(() => {
    const smart = !!props.smart;
    if (ready) post({ t: "mode", smart });
  });
  effect(() => {
    const on = !!props.busy;
    if (ready) post({ t: "busy", on });
  });
  effect(() => {
    // 离开终端页(压了 diff、开了看图器)就收起键盘
    if (props.active === false && ready) post({ t: "blur" });
  });
  effect(() => {
    // 看图器 / 写一段这些浮层盖着时:Esc 由浮层接管;没有浮层 Esc 仍发给终端
    const on = props.active === false;
    if (ready) post({ t: "overlay", on });
  });
  props.handle?.({
    paste: (text, enter) => post({ t: "paste", d: text, enter: !!enter }),
    focus: () => post({ t: "focus" }),
    blur: () => post({ t: "blur" }),
  });

  const onMessage = (e: { data: string }) => {
    let m: PageMsg;
    try {
      m = JSON.parse(e.data);
    } catch {
      return;
    }
    switch (m.t) {
      case "ready":
        ready = true;
        info.renderer = m.renderer;
        post({ t: "lang", lang: untracked(lang) });
        post(untracked(sendTheme));
        post({ t: "mode", smart: untracked(() => !!props.smart) });
        post({ t: "busy", on: untracked(() => !!props.busy) });
        post({ t: "overlay", on: untracked(() => props.active === false) });
        props.onInfo?.({ ...info });
        flush();
        uncover();
        break;
      case "in":
        conn.send(m.d);
        break;
      case "size":
        info.cols = m.cols;
        info.rows = m.rows;
        // 没有时间线的连接(演示用的假会话)不分谁的尺寸,照旧都报;老页面不带 take 也照旧
        if (m.take !== false || !conn.timeline) conn.resize(m.cols, m.rows);
        props.onInfo?.({ ...info });
        break;
      case "path": {
        const { path, line, rect } = m;
        if (!rect || !web) {
          props.onOpenPath?.(path, line, null);
          break;
        }
        // 页面里的坐标 + WebView 在屏幕上的位置
        void web.measure().then((at) => {
          const r = at ? { x: at.pagePosition.x + rect.x, y: at.pagePosition.y + rect.y, w: rect.w, h: rect.h } : null;
          props.onOpenPath?.(path, line, r);
        });
        break;
      }
      case "release":
        conn.release?.();
        break;
      case "compose":
        props.onCompose?.();
        break;
      case "tl-follow":
      case "tl-need":
        conn.timeline?.request(m);
        break;
      case "esc":
        closeTopOverlay();
        break;
      case "copied":
        props.onLog?.(`copied ${m.chars} chars via ${m.how}`);
        break;
      case "log":
        props.onLog?.(m.msg);
        break;
      case "stress":
        props.onStress?.(m.fps);
        break;
    }
  };

  return (
    <View class={props.class ?? "flex-1"}>
      <WebView
        ref={(r) => (web = r)}
        html={TERMINAL_PAGE_HTML}
        scrollable={false}
        onMessage={onMessage}
        testID={props.testID}
        class="flex-1"
        style={{ backgroundColor: String(token("term")) }}
      />
      <If when={covered()}>
        <View testID="term-cover" class="absolute inset-0 items-center justify-center bg-term" style={{ opacity: cover, pointerEvents: "none" }}>
          <Text class="text-sm text-term-dim">{t().term.attaching}</Text>
        </View>
      </If>
    </View>
  );
}
