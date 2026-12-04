// 手机网页「终端」区域的文字:终端页外壳(pages/Terminal.tsx)、终端组件,以及终端 iframe 页(term-web)。
// **这个文件不能引 nsh**:term-web 是另一个打包(esbuild,iframe 里没有 nsh),也从这里取文字。
// 加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
import type { Lang } from "./lang";

export interface Text {
  // ── 终端页外壳 ──
  /** 页头:没有 worktree 名时 */
  title: string;
  /** 会话不在 gtree 手里 */
  notInGtree: string;
  /** 列表里已经没有它了 */
  ended: string;
  sendPhoto: string;
  smart: string;
  raw: string;
  notFoundOnComputer: (file: string) => string;
  reconnecting: string;
  /** 正在接上电脑上的终端 */
  attaching: string;
  /** 远端终端已关(写进终端里的一行) */
  closedOnComputer: string;
  // ── 写一段 ──
  writeTo: (who: string) => string;
  composeHint: string;
  composePlaceholder: string;
  collapse: string;
  send: string;
  // ── 选择面板 ──
  /** 授权的标题:「它要修改文件」(中文前面加「它」) */
  itWants: (title: string) => string;
  expand: string;
  risky: string;
  // ── 终端 iframe 页(term-web)──
  newContent: string;
  ctrlNext: string;
  ccAsk: string;
  ccYes: string;
  ccTip: string;
  dpad: string;
  keysBar: string;
  modeKeyLabel: string;
  /** ⇧Tab 下面的小字 */
  modeKey: string;
  dirKey: string;
  composeKey: string;
  panelTitle: string;
  panelHint: string;
  copy: string;
  done: string;
  interrupted: string;
  fontInfo: (size: number, cols: number) => string;
  copiedSel: string;
  copiedAll: string;
  copyFail: string;
  /** 尺寸归谁(顶上那条) */
  own: { desk: string; use: string; phone: string; back: string; wait: string; lost: string };
  /** 历史区顶上的提示(备用屏时) */
  noteAlt: string;
  notePreRemote: string;
  // ── 演示终端(假的 Claude Code 输出)──
  demo: {
    verbs: string[];
    interrupt: string;
    scrolled: (n: number) => string;
    waiting: string;
    autoAccept: string;
    shortcuts: string;
    gotIt: string;
    gotItTail: string;
    modeSwitched: string;
    holdOff: string;
    goWith: (label: string) => string;
    commits: string[];
    focus: string;
    focusTail: string;
    confirm: string;
    thinking: string;
    handled: string;
    added: string;
    todo: string;
    todoTail: string;
  };
}

export const en: Text = {
  title: "Terminal",
  notInGtree: "This session runs in another terminal, not in gtree. The phone can only show its status.",
  ended: "Ended",
  sendPhoto: "Send it a photo",
  smart: "Smart",
  raw: "Raw",
  notFoundOnComputer: (f) => `Can't find ${f} on the computer`,
  reconnecting: "Reconnecting to the computer…",
  attaching: "Connecting to the terminal on the computer…",
  closedOnComputer: "This terminal was closed on the computer",
  writeTo: (who) => `Write to ${who}`,
  composeHint: "Dictation works too",
  composePlaceholder: "What should it do? Write long text and edits here",
  collapse: "Hide",
  send: "Send",
  itWants: (s) => s,
  expand: "Expand",
  risky: "Risky",
  newContent: "↓ New output",
  ctrlNext: "Next key is sent with Ctrl",
  ccAsk: "Interrupt what it's doing?",
  ccYes: "Interrupt",
  ccTip: "Hold ^C to interrupt directly",
  dpad: "Arrow keys",
  keysBar: "Shortcut keys",
  modeKeyLabel: "Switch mode (same as shift+tab on the computer: Claude Code cycles default / accept edits / plan / auto)",
  modeKey: "mode",
  dirKey: "Arrow keys: hold and drag in a direction, tap to open the arrow pad",
  composeKey: "Write a message",
  panelTitle: "Select text",
  panelHint: "Content as of opening · select, then copy from the menu",
  copy: "Copy",
  done: "Done",
  interrupted: "Interrupted",
  fontInfo: (size, cols) => `Font ${size} · ${cols} columns`,
  copiedSel: "Copied the selection",
  copiedAll: "Copied everything",
  copyFail: "Can't copy. Long-press to select, then use the system menu",
  own: {
    desk: "Showing the computer's size",
    use: "Use phone size",
    phone: "Using the phone's size",
    back: "Give back",
    wait: "Switching…",
    lost: "Back to the computer's size",
  },
  noteAlt: "This program is in full-screen mode (alternate screen), so its history can't be scrolled here. It will be once it leaves full screen.",
  notePreRemote:
    "This Claude Code session was started before remote access was turned on, so its history can't be scrolled on the phone while it's full screen. Reopen the session (new, or resume this one) to get scrollable history.",
  demo: {
    verbs: ["Thinking", "Pondering", "Compiling", "Checking", "Tidying"],
    interrupt: "esc to interrupt",
    scrolled: (n) => `↑ scrolled up ${n} lines`,
    waiting: "● waiting for you",
    autoAccept: "● accept edits on",
    shortcuts: "  ? for shortcuts  ",
    gotIt: " Got it, I'll change it that way. First a look at ",
    gotItTail: " and its reconnect logic.",
    modeSwitched: "  ⏵⏵ plan mode on (shift+tab to cycle)",
    holdOff: " OK, I'll leave it. What would you like me to do?",
    goWith: (l) => ` OK, going with "${l}".`,
    commits: ["Reconnect after a dropped link", "Add heartbeat", "Tidy logs", "Translate the overlap hint", "Sort the file tree by segment"],
    focus: " The changes are in ",
    focusTail: ": wide characters take two cells; the second one is a spacer to skip.",
    confirm: "I need you to confirm this.",
    thinking: "  ✻ Thinking: reconnect after 1s, 2s, 4s… up to every 30s; no heartbeat reply in 15s counts as dropped.",
    handled: " handled",
    added: " added 3 lines",
    todo: " turn SGR mouse wheel into ",
    todoTail: " for the PTY",
  },
};

export const ja: Text = {
  title: "ターミナル",
  notInGtree: "このセッションは別のターミナルで動いていて、gtree の管理外です。スマホでは状態だけ見られます。",
  ended: "終了",
  sendPhoto: "画像を送る",
  smart: "シンプル",
  raw: "そのまま",
  notFoundOnComputer: (f) => `パソコンに ${f} が見つかりません`,
  reconnecting: "パソコンに再接続しています…",
  attaching: "パソコンのターミナルに接続しています…",
  closedOnComputer: "このターミナルはパソコンで閉じられました",
  writeTo: (who) => `${who} に書く`,
  composeHint: "音声入力も使えます",
  composePlaceholder: "何をしてほしいですか?長い文や途中の修正はここで",
  collapse: "閉じる",
  send: "送信",
  itWants: (s) => s,
  expand: "開く",
  risky: "リスクあり",
  newContent: "↓ 新しい出力",
  ctrlNext: "次のキーは Ctrl 付きで送ります",
  ccAsk: "いまの作業を中断しますか?",
  ccYes: "中断",
  ccTip: "^C を長押しするとすぐ中断します",
  dpad: "矢印キー",
  keysBar: "ショートカットキー",
  modeKeyLabel: "モード切替(パソコンの shift+tab と同じ:Claude Code がデフォルト / 編集を自動承認 / プラン / 自動 を順に切り替え)",
  modeKey: "モード",
  dirKey: "矢印キー:押したまま方向へドラッグ、タップで矢印パッドを開く",
  composeKey: "文章を書く",
  panelTitle: "テキストを選択",
  panelHint: "開いた時点の内容 · 選択してシステムメニューでコピー",
  copy: "コピー",
  done: "完了",
  interrupted: "中断しました",
  fontInfo: (size, cols) => `文字サイズ ${size} · 1 行 ${cols} 文字`,
  copiedSel: "選択部分をコピーしました",
  copiedAll: "すべてコピーしました",
  copyFail: "コピーできません。長押しで選択してシステムメニューからコピーしてください",
  own: {
    desk: "パソコンのサイズで表示中",
    use: "スマホのサイズにする",
    phone: "スマホのサイズで使用中",
    back: "パソコンに戻す",
    wait: "切り替え中…",
    lost: "パソコンのサイズに戻りました",
  },
  noteAlt: "プログラムが全画面表示中(代替スクリーン)のため、上にスクロールしても履歴は見られません。全画面を抜けると見られます。",
  notePreRemote:
    "この Claude Code セッションはリモートアクセスを有効にする前に起動されたため、全画面表示中はスマホで履歴を見られません。セッションを開き直す(新規、またはこのセッションを再開)と見られるようになります。",
  demo: {
    verbs: ["考え中", "検討中", "コンパイル中", "確認中", "整理中"],
    interrupt: "esc で中断",
    scrolled: (n) => `↑ ${n} 行さかのぼり中`,
    waiting: "● あなたを待っています",
    autoAccept: "● 編集を自動承認",
    shortcuts: "  ? ショートカット  ",
    gotIt: " 了解、その方針で直します。まず ",
    gotItTail: " の再接続ロジックを見ます。",
    modeSwitched: "  ⏵⏵ プランモードに切替(shift+tab でさらに切替)",
    holdOff: " わかりました、触らずにおきます。どうしましょうか?",
    goWith: (l) => ` わかりました、「${l}」で進めます。`,
    commits: ["切断後に再接続しない問題を修正", "ハートビートを追加", "ログを整理", "競合の通知を翻訳", "ファイルツリーを区切りごとに並べ替え"],
    focus: " 変更は ",
    focusTail: " に集中しています。全角文字は 2 マス使い、2 マス目は飛ばすべき埋め草です。",
    confirm: "確認をお願いします。",
    thinking: "  ✻ 思考:切断後は 1 秒、2 秒、4 秒… で再接続、最大 30 秒ごと。ハートビートが 15 秒返らなければ切断扱い。",
    handled: " 対応済み",
    added: " 3 行追加",
    todo: " SGR のマウスホイールを ",
    todoTail: " に変換して PTY へ",
  },
};

export const zh: Text = {
  title: "终端",
  notInGtree: "这个会话开在别的终端里,不在 gtree 手里,手机上只能看状态。",
  ended: "已结束",
  sendPhoto: "发图片给它",
  smart: "精简",
  raw: "完整",
  notFoundOnComputer: (f) => `电脑上找不到 ${f}`,
  reconnecting: "正在重新连接电脑…",
  attaching: "正在接上电脑上的终端…",
  closedOnComputer: "这个终端在电脑上已经关了",
  writeTo: (who) => `写给 ${who}`,
  composeHint: "可以用语音输入,写完点发送",
  composePlaceholder: "想让它做什么?长句、改中间的字都在这里写",
  collapse: "收起",
  send: "发送",
  itWants: (s) => `它${s}`,
  expand: "展开",
  risky: "有风险",
  newContent: "↓ 有新内容",
  ctrlNext: "下一个键会带 Ctrl",
  ccAsk: "打断它正在做的事?",
  ccYes: "打断",
  ccTip: "按住 ^C 可以直接打断",
  dpad: "方向键",
  keysBar: "快捷键",
  modeKeyLabel: "切换模式(同电脑上按 shift+tab:Claude Code 在 默认 / 自动接受编辑 / 计划 / 自动 之间轮换)",
  modeKey: "模式",
  dirKey: "方向键:按住往一个方向拖,轻点打开方向键",
  composeKey: "写一段",
  panelTitle: "选择文本",
  panelHint: "这是打开时的内容 · 拖选后用系统菜单复制",
  copy: "复制",
  done: "完成",
  interrupted: "已打断",
  fontInfo: (size, cols) => `字号 ${size} · 每行 ${cols} 字`,
  copiedSel: "已复制选中的部分",
  copiedAll: "已复制全部",
  copyFail: "复制不了,长按选中后用系统菜单复制",
  own: { desk: "按电脑的尺寸显示", use: "用手机尺寸", phone: "正在用手机尺寸", back: "还给电脑", wait: "正在切换…", lost: "已换回电脑的尺寸" },
  noteAlt: "程序正在全屏显示(备用屏),这时往上翻看不到它的历史;它退出全屏后就能翻。",
  notePreRemote: "这个 Claude Code 会话是开远程访问之前起的,全屏显示时手机翻不到它的历史。重开一个会话(新开或接着这个会话)就能翻历史。",
  demo: {
    verbs: ["正在思考", "正在推敲", "正在编译", "正在核对", "正在整理"],
    interrupt: "esc 打断",
    scrolled: (n) => `↑ 往上翻了 ${n} 行`,
    waiting: "● 在等你",
    autoAccept: "● 自动接受编辑",
    shortcuts: "  ? 快捷键  ",
    gotIt: " 收到,我按这个改。先看一下 ",
    gotItTail: " 那段重连逻辑。",
    modeSwitched: "  ⏵⏵ 切换模式:计划模式(shift+tab 再切)",
    holdOff: " 好,那我先不动。你想让我怎么做?",
    goWith: (l) => ` 好,按「${l}」来做。`,
    commits: ["修好断线后不重连", "加上心跳", "整理日志", "同改提示改成中文", "文件树按段排序"],
    focus: " 改动集中在 ",
    focusTail: ",宽字符(中文)占两格,第二格是占位,要跳过。",
    confirm: "我需要你确认一下。",
    thinking: "  ✻ 思考:断线后按 1s、2s、4s… 重连,最多 30s 一次;心跳 15 秒没回就算断。",
    handled: " 已处理",
    added: " 加了 3 行",
    todo: " 把 SGR 鼠标滚轮转成 ",
    todoTail: " 发给 PTY",
  },
};

/** 终端 iframe(没有 nsh)用:按语言取。 */
export const TERM_TEXT: Record<Lang, Text> = { en, ja, zh };
