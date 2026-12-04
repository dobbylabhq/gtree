// 手机网页「对话页」的文字(pages/Chat.tsx、remote/convo.ts、ui/answer.tsx 的回答按钮、演示对话)。
// 加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
export interface Text {
  /** 时长:秒 / 分秒 / 分 / 时分 */
  durSec: (s: number) => string;
  durMinSec: (m: number, s: number) => string;
  durMin: (m: number) => string;
  durHourMin: (h: number, m: number) => string;
  /** 工具名 → 动词(「运行」「读取」);不在表里的直接显示工具名 */
  verbs: Record<string, string>;
  /** 权限模式 */
  modes: Record<string, string>;
  cmdCompact: string;
  cmdClear: string;
  statusWaiting: string;
  statusExited: string;
  /** 「正在运行:跑测试 · 12 秒」 */
  statusRunning: (verb: string, title: string, since: string) => string;
  statusThinking: (since: string) => string;
  phaseWaiting: string;
  phaseWorking: string;
  phaseExited: string;
  phaseIdle: string;
  pickFailed: string;
  relayCost: string;
  titleFallback: string;
  openTermLabel: string;
  noRecord: string;
  openTerminal: string;
  loadingEarlier: string;
  empty: string;
  connecting: string;
  /** 「模式:自动」 */
  mode: (m: string) => string;
  commands: string;
  /** 「3 张图 ✕」 */
  imagesChip: (n: number) => string;
  attachLabel: string;
  placeholderBusy: string;
  placeholder: string;
  send: string;
  holdToStop: string;
  holdToStopHint: string;
  /** 「这一轮用了 1 分 16 秒」 */
  turnTook: (d: string) => string;
  notSent: (why: string) => string;
  sending: string;
  queued: string;
  imageOnly: string;
  imagesAttached: (n: number) => string;
  resend: string;
  discard: string;
  stepsDone: (n: number) => string;
  thoughtFor: (d: string) => string;
  thoughtBriefly: string;
  took: (d: string) => string;
  workingSummary: (s: string) => string;
  stepRunning: string;
  stepFailed: string;
  moreLines: (n: number) => string;
  askedUnanswered: string;
  asked: string;
  askWaiting: string;
  ownAnswer: string;
  interrupted: string;
  bgDone: (what: string) => string;
  /** 后台任务「Agent "x" finished」→ 「子 agent「x」做完了」 */
  subagentDone: (name: string) => string;
  whileAway: string;
  /** remote/convo.ts:发话被电脑拒绝的原因 */
  sayErr: Record<string, string>;
  sayErrDefault: string;
  /** ui/answer.tsx:回答后撤回条 / 按钮 */
  pickedN: (n: number) => string;
  approved: string;
  denied: string;
  allowed: string;
  allowedAlways: string;
  picked: (label: string) => string;
  deny: string;
  allow: string;
  scope: (s: string) => string;
  holdApprove: string;
  holdAllow: string;
  holdLonger: string;
  holdAbout: string;
  lastSaid: string;
  undo: string;
}

export const en: Text = {
  durSec: (s) => `${s}s`,
  durMinSec: (m, s) => `${m}m ${s}s`,
  durMin: (m) => `${m}m`,
  durHourMin: (h, m) => `${h}h ${m}m`,
  verbs: {
    Bash: "Run",
    Read: "Read",
    Edit: "Edit",
    MultiEdit: "Edit",
    Write: "Write",
    NotebookEdit: "Edit",
    Grep: "Search",
    Glob: "Find files",
    WebSearch: "Search web",
    WebFetch: "Open page",
    Agent: "Start subagent",
    Task: "Start subagent",
    SendMessage: "Message subagent",
    ToolSearch: "Load tools",
    Skill: "Use skill",
  },
  modes: { auto: "Auto", manual: "Ask each time", accept_edits: "Accept edits", plan: "Plan", bypass: "Bypass all" },
  cmdCompact: "Compact the context and keep going",
  cmdClear: "Clear this conversation and start over",
  statusWaiting: "Waiting for your approval / answer (handle it in Waiting or the terminal)",
  statusExited: "Claude Code has exited",
  statusRunning: (verb, title, since) => `${verb}: ${title} · ${since}`,
  statusThinking: (since) => `Thinking · ${since}`,
  phaseWaiting: "waiting for you",
  phaseWorking: "working",
  phaseExited: "exited",
  phaseIdle: "idle",
  pickFailed: "Couldn't open your photos",
  relayCost: "The terminal goes through the relay and uses more data",
  titleFallback: "Chat",
  openTermLabel: "View terminal",
  noRecord: "No record of this session was found (the gtree Claude Code integration may not be installed). Only the terminal is available.",
  openTerminal: "Open terminal",
  loadingEarlier: "Loading earlier messages…",
  empty: "No messages yet",
  connecting: "Connecting to your computer…",
  mode: (m) => `Mode: ${m}`,
  commands: "Commands",
  imagesChip: (n) => `${n} ${n === 1 ? "image" : "images"} ✕`,
  attachLabel: "Attach images",
  placeholderBusy: "It's working; your message will be queued",
  placeholder: "Message Claude",
  send: "Send",
  holdToStop: "Hold to stop",
  holdToStopHint: "Hold to stop (same as pressing Esc in the terminal)",
  turnTook: (d) => `This turn took ${d}`,
  notSent: (why) => `Not sent: ${why}`,
  sending: "Sending…",
  queued: "Sent while it was working",
  imageOnly: "(image)",
  imagesAttached: (n) => `${n} ${n === 1 ? "image" : "images"} attached`,
  resend: "Resend",
  discard: "Discard",
  stepsDone: (n) => `${n} ${n === 1 ? "step" : "steps"}`,
  thoughtFor: (d) => `thought for ${d}`,
  thoughtBriefly: "Thought briefly",
  took: (d) => `took ${d}`,
  workingSummary: (s) => `Working · ${s}`,
  stepRunning: "running",
  stepFailed: "failed",
  moreLines: (n) => `${n} lines in total; see the full output on your computer`,
  askedUnanswered: "Asked you (no answer)",
  asked: "Asked you",
  askWaiting: "Waiting for your answer (choose in Waiting or the terminal)",
  ownAnswer: "Your own answer",
  interrupted: "You interrupted this turn",
  bgDone: (what) => `Background task done: ${what}`,
  subagentDone: (name) => `subagent "${name}" finished`,
  whileAway: "While you were away",
  sayErr: {
    closed: "This tab was closed on the computer",
    not_agent: "It has exited",
    waiting_user: "It's waiting on the prompt above; handle that first",
    draft: "Its input box on the computer has unsent text; deal with it there",
    no_input_box: "It isn't at its input box right now (a menu may be open)",
    no_paste: "It isn't taking messages right now",
    busy: "It's working",
    missing_image: "The image didn't upload; try again",
  },
  sayErrDefault: "Not delivered",
  pickedN: (n) => `Chose ${n}`,
  approved: "Approved",
  denied: "Denied",
  allowed: "Allowed",
  allowedAlways: "Allowed; won't ask again for this",
  picked: (label) => `Chose "${label}"`,
  deny: "Deny",
  allow: "Allow",
  scope: (s) => `Scope: ${s}`,
  holdApprove: "Hold to approve",
  holdAllow: "Hold to allow",
  holdLonger: "Hold a bit longer",
  holdAbout: "Hold for about 1 second",
  lastSaid: "What it last said",
  undo: "Undo",
};

export const ja: Text = {
  durSec: (s) => `${s} 秒`,
  durMinSec: (m, s) => `${m} 分 ${s} 秒`,
  durMin: (m) => `${m} 分`,
  durHourMin: (h, m) => `${h} 時間 ${m} 分`,
  verbs: {
    Bash: "実行",
    Read: "読み込み",
    Edit: "編集",
    MultiEdit: "編集",
    Write: "書き込み",
    NotebookEdit: "編集",
    Grep: "検索",
    Glob: "ファイル検索",
    WebSearch: "Web 検索",
    WebFetch: "Web ページを開く",
    Agent: "サブエージェント起動",
    Task: "サブエージェント起動",
    SendMessage: "サブエージェントに伝言",
    ToolSearch: "ツール読み込み",
    Skill: "スキル使用",
  },
  modes: { auto: "自動", manual: "毎回確認", accept_edits: "編集を自動承認", plan: "プラン", bypass: "すべて許可" },
  cmdCompact: "コンテキストを圧縮して続ける",
  cmdClear: "この会話を消去してやり直す",
  statusWaiting: "許可・回答待ち(「待機中」タブかターミナルで対応)",
  statusExited: "Claude Code は終了しました",
  statusRunning: (verb, title, since) => `${verb}中:${title} · ${since}`,
  statusThinking: (since) => `考え中 · ${since}`,
  phaseWaiting: "あなた待ち",
  phaseWorking: "作業中",
  phaseExited: "終了",
  phaseIdle: "待機",
  pickFailed: "写真を開けませんでした",
  relayCost: "ターミナル画面は中継経由のため、通信量が多めになります",
  titleFallback: "会話",
  openTermLabel: "ターミナルを見る",
  noRecord: "このセッションの記録が見つかりません(gtree の Claude Code 連携が未インストールかもしれません)。ターミナルのみ表示できます。",
  openTerminal: "ターミナルを開く",
  loadingEarlier: "以前のメッセージを読み込み中…",
  empty: "まだ会話はありません",
  connecting: "パソコンに接続中…",
  mode: (m) => `モード:${m}`,
  commands: "コマンド",
  imagesChip: (n) => `画像 ${n} 枚 ✕`,
  attachLabel: "画像を添付",
  placeholderBusy: "作業中です。送ると順番待ちになります",
  placeholder: "Claude にメッセージ",
  send: "送信",
  holdToStop: "長押しで停止",
  holdToStopHint: "長押しで停止(ターミナルで Esc を押すのと同じ)",
  turnTook: (d) => `このターン:${d}`,
  notSent: (why) => `未送信:${why}`,
  sending: "送信中…",
  queued: "作業中に送ったメッセージ",
  imageOnly: "(画像)",
  imagesAttached: (n) => `画像 ${n} 枚を添付`,
  resend: "再送",
  discard: "送らない",
  stepsDone: (n) => `${n} 件の作業`,
  thoughtFor: (d) => `思考 ${d}`,
  thoughtBriefly: "少し考えました",
  took: (d) => `所要 ${d}`,
  workingSummary: (s) => `作業中 · ${s}`,
  stepRunning: "実行中",
  stepFailed: "失敗",
  moreLines: (n) => `全 ${n} 行。完全な出力はパソコンで確認してください`,
  askedUnanswered: "質問がありました(未回答)",
  asked: "質問がありました",
  askWaiting: "回答待ち(「待機中」タブかターミナルで選択)",
  ownAnswer: "自分で入力した回答",
  interrupted: "このターンを中断しました",
  bgDone: (what) => `バックグラウンド作業完了:${what}`,
  subagentDone: (name) => `サブエージェント「${name}」が完了`,
  whileAway: "離れている間に",
  sayErr: {
    closed: "このタブはパソコンで閉じられています",
    not_agent: "すでに終了しています",
    waiting_user: "上のプロンプトへの対応待ちです。先にそちらを処理してください",
    draft: "パソコン側の入力欄に未送信の文字があります。パソコンで対応してください",
    no_input_box: "いまは入力欄にいません(メニューが開いているかもしれません)",
    no_paste: "いまはメッセージを受け付けていません",
    busy: "作業中です",
    missing_image: "画像を送れませんでした。もう一度お試しください",
  },
  sayErrDefault: "届きませんでした",
  pickedN: (n) => `${n} を選択`,
  approved: "承認しました",
  denied: "拒否しました",
  allowed: "許可しました",
  allowedAlways: "許可しました(今後は確認しません)",
  picked: (label) => `「${label}」を選択`,
  deny: "拒否",
  allow: "許可",
  scope: (s) => `範囲:${s}`,
  holdApprove: "長押しで承認",
  holdAllow: "長押しで許可",
  holdLonger: "もう少し長く押してください",
  holdAbout: "約 1 秒長押し",
  lastSaid: "最後の発言",
  undo: "取り消す",
};

export const zh: Text = {
  durSec: (s) => `${s} 秒`,
  durMinSec: (m, s) => `${m} 分 ${s} 秒`,
  durMin: (m) => `${m} 分`,
  durHourMin: (h, m) => `${h} 小时 ${m} 分`,
  verbs: {
    Bash: "运行",
    Read: "读取",
    Edit: "修改",
    MultiEdit: "修改",
    Write: "写入",
    NotebookEdit: "修改",
    Grep: "搜索",
    Glob: "找文件",
    WebSearch: "搜网页",
    WebFetch: "打开网页",
    Agent: "派出子 agent",
    Task: "派出子 agent",
    SendMessage: "给子 agent 留话",
    ToolSearch: "加载工具",
    Skill: "用技能",
  },
  modes: { auto: "自动", manual: "逐项确认", accept_edits: "自动接受编辑", plan: "计划模式", bypass: "全放开" },
  cmdCompact: "压缩上下文,接着聊",
  cmdClear: "清空这段对话,重新开始",
  statusWaiting: "在等你处理授权 / 问题(去「等你」页或终端里处理)",
  statusExited: "Claude Code 已经退出了",
  statusRunning: (verb, title, since) => `正在${verb}:${title} · ${since}`,
  statusThinking: (since) => `在想 · ${since}`,
  phaseWaiting: "在等你",
  phaseWorking: "在干活",
  phaseExited: "已退出",
  phaseIdle: "空闲",
  pickFailed: "没能打开相册",
  relayCost: "终端画面经中继传,会多耗一些流量",
  titleFallback: "对话",
  openTermLabel: "看终端",
  noRecord: "没找到这个会话的记录(可能没装 gtree 的 Claude Code 集成),只能看终端。",
  openTerminal: "打开终端",
  loadingEarlier: "正在加载更早的…",
  empty: "还没有对话",
  connecting: "正在连接电脑…",
  mode: (m) => `模式:${m}`,
  commands: "命令",
  imagesChip: (n) => `${n} 张图 ✕`,
  attachLabel: "附图片",
  placeholderBusy: "它在干活,发的话会排队",
  placeholder: "给 Claude 发消息",
  send: "发送",
  holdToStop: "长按停下",
  holdToStopHint: "长按停下(相当于在终端里按 Esc)",
  turnTook: (d) => `这一轮用了 ${d}`,
  notSent: (why) => `没送到:${why}`,
  sending: "发送中…",
  queued: "它干活时你插的话",
  imageOnly: "(图片)",
  imagesAttached: (n) => `附了 ${n} 张图片`,
  resend: "重发",
  discard: "不发了",
  stepsDone: (n) => `做了 ${n} 件事`,
  thoughtFor: (d) => `想了 ${d}`,
  thoughtBriefly: "想了一下",
  took: (d) => `用时 ${d}`,
  workingSummary: (s) => `正在干活 · ${s}`,
  stepRunning: "进行中",
  stepFailed: "失败",
  moreLines: (n) => `一共 ${n} 行,完整输出在电脑上看`,
  askedUnanswered: "问过你(你没回答)",
  asked: "问过你",
  askWaiting: "在等你回答(去「等你」页或终端里选)",
  ownAnswer: "你自己写的",
  interrupted: "你打断了这一轮",
  bgDone: (what) => `后台任务完成:${what}`,
  subagentDone: (name) => `子 agent「${name}」做完了`,
  whileAway: "你离开期间",
  sayErr: {
    closed: "这个标签在电脑上已经关了",
    not_agent: "它已经退出了",
    waiting_user: "它在等你处理上面的提示,先处理那个",
    draft: "电脑上它的输入框里有没发出去的字,去电脑上处理",
    no_input_box: "它现在没停在输入框上(可能开着菜单)",
    no_paste: "它现在不收消息",
    busy: "它正在干活",
    missing_image: "图片没传上去,再试一次",
  },
  sayErrDefault: "没送到",
  pickedN: (n) => `已选 ${n}`,
  approved: "已批准",
  denied: "已拒绝",
  allowed: "已允许",
  allowedAlways: "已允许,以后这类不再问",
  picked: (label) => `已选「${label}」`,
  deny: "拒绝",
  allow: "允许",
  scope: (s) => `范围:${s}`,
  holdApprove: "按住批准",
  holdAllow: "按住允许",
  holdLonger: "再按久一点,松早了不算",
  holdAbout: "按住约 1 秒",
  lastSaid: "它最后说",
  undo: "撤回",
};
