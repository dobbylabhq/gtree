// 手机网页「首页」区域的文字:外壳(标签栏、横幅、重连提示)、「等你」「全部」、agent 状态、委派 / 授权卡片的标题和选项、
// 命令风险的说明、推送开关的报错、相册。加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
export interface Text {
  // 标签栏
  tabWaiting: string;
  tabAll: string;
  tabSettings: string;
  // 演示横幅
  bannerConflictTitle: string;
  bannerWaitingTitle: (who: string) => string;
  bannerWaitingBody: (branch: string) => string;
  /** 「gtravel 的 login-page 和 api-session 都在改 」+ 文件名 */
  bannerConflictBody: (project: string, a: string, b: string) => string;
  reconnecting: string;
  /** 第一次连电脑时顶上那条细提示 */
  connecting: string;
  // 「等你」
  waitingSummary: (agents: number, delegates: number) => string;
  connectingTo: (name: string) => string;
  reconnectingTo: (name: string) => string;
  connectedTo: (name: string) => string;
  loading: string;
  lastOne: string;
  swipeHint: string;
  externalNote: string;
  answerInTerminal: string;
  delegate: string;
  delegateFrom: (from: string) => string;
  someAgent: string;
  justStopped: string;
  waitedMin: (n: number) => string;
  risky: string;
  truncated: string;
  imagesChanged: (n: number) => string;
  filesChanged: (n: number) => string;
  allChanges: string;
  openTerminal: string;
  /** 卡片上「看对话」(Claude Code 先进对话页) */
  openChat: string;
  sendPhoto: string;
  delegateTask: string;
  delegateSend: string;
  delegateConfirm: string;
  delegateInterrupt: string;
  delegateNote: string;
  allClear: string;
  allClearBody: string;
  handledToday: (n: number) => string;
  seeAll: string;
  /** App 里还没有推送(阶段 3):「都处理完了」下面那句不提推送 */
  allClearBodyApp: string;
  // 首屏缓存(mobile.md 1c):打开时先画上次的样子
  /** 多久以前:刚才 / N 分钟前 / N 小时前 / N 天前(参数是秒) */
  ago: (sec: number) => string;
  /** 页头副标题:「3 小时前的样子 · 正在接上 MacBook…」 */
  staleConnecting: (ago: string, name: string) => string;
  /** 20 秒还没接上:「没接上 MacBook · 显示的是 3 小时前的样子」 */
  staleOffline: (ago: string, name: string) => string;
  /** 回答按钮还灰着时点了 */
  notYetConnected: string;
  // 「都处理完了」下面的「在干活」
  workingTitle: (n: number) => string;
  moreWorking: (n: number) => string;
  // 回答送到没有(撤回条的位置)
  delivered: (who: string) => string;
  sending: (who: string) => string;
  notDelivered: (who: string) => string;
  // 「全部」
  allSummary: (waiting: number, working: number, idle: number) => string;
  noAgents: string;
  notInGtree: string;
  simulator: string;
  // agent 状态
  statusWaiting: string;
  statusWorking: string;
  statusIdle: string;
  // store 里替 agent 写的一句话
  gotAnswer: string;
  continuing: (choice: string) => string;
  waitNote: (file: string) => string;
  newSession: (task: string) => string;
  // 委派 / 授权卡片(remote/map.ts)
  dOpen: (to: string, program: string) => string;
  dSend: (to: string, program: string) => string;
  dInterrupt: (to: string, program: string) => string;
  dApprove: string;
  dUnverified: string;
  approveStart: string;
  approveStop: string;
  approve: string;
  deny: string;
  denyHintDelegate: string;
  denyHint: string;
  allow: string;
  alwaysAllow: string;
  askRun: string;
  askEdit: string;
  askNod: string;
  askQuestion: string;
  // 命令风险(remote/risk.ts)
  riskDelete: string;
  riskPush: string;
  riskDiscard: string;
  riskDepsPublish: string;
  riskDepsUninstall: string;
  riskSoftware: string;
  riskDeps: string;
  riskCi: string;
  riskDeploy: string;
  riskCurlSh: string;
  riskSudo: string;
  riskPerms: string;
  // 推送开关(remote/push.ts)
  pushDenied: string;
  pushDismissed: string;
  pushUnsupported: string;
  pushFailed: string;
  pushOffline: string;
  pushRejected: string;
  // agent 被迫停下(电脑 `stop` 字段的 kind:usage_limit / network / auth_expired / account_unavailable / context_too_long / 其余)
  stopSub: (kind: string) => string;
  stopHow: (kind: string) => string;
  /** 几点恢复:今天 / 明天 / 更晚(月, 日) */
  stopBackAt: (clock: string) => string;
  stopBackTomorrow: (clock: string) => string;
  stopBackOn: (m: number, d: number, clock: string) => string;
  // 相册(pages/pictures.ts)
  albumFailed: string;
  sentTo: (who: string, n: number) => string;
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export const en: Text = {
  tabWaiting: "Waiting",
  tabAll: "All",
  tabSettings: "Settings",
  bannerConflictTitle: "Two agents are editing the same file",
  bannerWaitingTitle: (who) => `${who} is waiting for you`,
  bannerWaitingBody: (branch) => `It wants to push ${branch} to GitHub and needs your OK`,
  bannerConflictBody: (p, a, b) => `${a} and ${b} in ${p} are both editing `,
  reconnecting: "Reconnecting to your computer…",
  connecting: "Connecting to your computer…",
  waitingSummary: (n, d) =>
    n && d
      ? `${plural(n, "agent", "agents")}, ${plural(d, "delegation", "delegations")} waiting`
      : n
        ? `${plural(n, "agent is", "agents are")} waiting for you`
        : `${plural(d, "delegation", "delegations")} to approve`,
  connectingTo: (name) => `Connecting to ${name}…`,
  reconnectingTo: (name) => `Reconnecting to ${name}…`,
  connectedTo: (name) => `Connected to ${name}`,
  loading: "Connecting to your computer…",
  lastOne: "That was the last one",
  swipeHint: "Swipe away = later, moves to the back",
  externalNote: "It isn't running in a gtree terminal. You can only look from your phone — handle it on your computer.",
  answerInTerminal: "Answer in terminal",
  delegate: "Delegation",
  delegateFrom: (from) => `from ${from}`,
  someAgent: "an agent",
  justStopped: "Just stopped",
  waitedMin: (n) => `Waiting ${n} min`,
  risky: "Risky",
  truncated: "…the start is cut off (too long). Open the terminal to see all of it",
  imagesChanged: (n) => `Changed ${plural(n, "image", "images")}`,
  filesChanged: (n) => `Changed ${plural(n, "file", "files")}`,
  allChanges: "All changes",
  openTerminal: "Open its terminal",
  openChat: "Open the conversation",
  sendPhoto: "Send it a photo",
  delegateTask: "Task for it",
  delegateSend: "Message to send",
  delegateConfirm: "What to confirm",
  delegateInterrupt: "If you approve, your computer presses Esc for it and stops this turn.",
  delegateNote: "gtree on your computer carries it out. “Don't ask again” can only be chosen on the computer.",
  allClear: "All done",
  allClearBody: "When an agent stops and needs you, you'll get a notification on this phone.",
  handledToday: (n) => ` Handled ${n} on your phone today.`,
  seeAll: "See all agents",
  allClearBodyApp: "When an agent stops and needs you, it shows up here.",
  ago: (s) => (s < 90 ? "just now" : s < 3600 ? `${Math.round(s / 60)} min ago` : s < 86400 ? `${Math.round(s / 3600)} h ago` : `${Math.round(s / 86400)} d ago`),
  staleConnecting: (ago, name) => `As of ${ago} · connecting to ${name}…`,
  staleOffline: (ago, name) => `Can't reach ${name} · showing ${ago}`,
  notYetConnected: "Not connected to your computer yet — you can answer once it is",
  workingTitle: (n) => `Working · ${n}`,
  moreWorking: (n) => `${n} more working`,
  delivered: (who) => (who ? `Delivered · ${who}` : "Delivered"),
  sending: (who) => (who ? `Sending… · ${who}` : "Sending…"),
  notDelivered: (who) => (who ? `Didn't reach ${who} — the card is back` : "Didn't go through — the card is back"),
  allSummary: (w, k, i) => `${w} waiting · ${k} working · ${i} idle`,
  noAgents: "No agents are running in gtree on your computer yet.",
  notInGtree: "It isn't in a gtree terminal — you can only see its status",
  simulator: "Simulator it's using",
  statusWaiting: "Waiting for you",
  statusWorking: "Working",
  statusIdle: "Idle",
  gotAnswer: "Got your answer",
  continuing: (c) => `Back to work · you chose “${c}”`,
  waitNote: (f) => `You told it to wait until the other one finishes ${f}`,
  newSession: (task) => `New session: ${task}`,
  dOpen: (to, p) => `Wants to start ${p} on ${to}`,
  dSend: (to, p) => `Wants to send a message to ${p} on ${to}`,
  dInterrupt: (to, p) => `Wants to stop ${p} on ${to}`,
  dApprove: "Needs you to confirm something",
  dUnverified: "gtree can't tell which agent sent this request. Read it carefully before approving.",
  approveStart: "Approve & start",
  approveStop: "Approve stop",
  approve: "Approve",
  deny: "Deny",
  denyHintDelegate: "It'll know you said no",
  denyHint: "Tell it to try another way",
  allow: "Allow",
  alwaysAllow: "Always allow this kind",
  askRun: "Wants to run a command",
  askEdit: "Wants to edit a file",
  askNod: "Needs your OK",
  askQuestion: "It's asking you",
  stopSub: (k) =>
    ({ usage_limit: "Out of usage", network: "Connection dropped mid-way", auth_expired: "Sign-in expired", account_unavailable: "Account unavailable for now", context_too_long: "Conversation too long, stopped" } as Record<string, string>)[k] ??
    "Error on their end, stopped",
  stopHow: (k) =>
    ({
      usage_limit: 'Say "continue" once it\'s back',
      network: 'Say "continue" once you\'re back online',
      auth_expired: "Type /login in this terminal",
      account_unavailable: "Check your AI account or provider settings",
      context_too_long: 'Type /compact, then say "continue" — or start a new one',
    } as Record<string, string>)[k] ?? 'Say "continue" to try again',
  stopBackAt: (c) => `back at ${c}`,
  stopBackTomorrow: (c) => `back tomorrow ${c}`,
  stopBackOn: (m, d, c) => `back ${["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][m - 1]} ${d}, ${c}`,
  riskDelete: "This command deletes files",
  riskPush: "This command pushes commits to a remote, where others can see them",
  riskDiscard: "This command throws away uncommitted changes or branches",
  riskDepsPublish: "This command installs, updates or publishes packages",
  riskDepsUninstall: "This command installs or removes packages",
  riskSoftware: "This command installs or removes software",
  riskDeps: "This command installs packages",
  riskCi: "This touches CI configuration",
  riskDeploy: "This involves a deployment",
  riskCurlSh: "This command downloads a script and runs it right away",
  riskSudo: "This command needs admin rights",
  riskPerms: "This command changes file permissions or disks in bulk",
  pushDenied: "Notifications are blocked. Allow them for this site in system settings, then come back and turn this on.",
  pushDismissed: "Notifications weren't allowed, so push is off.",
  pushUnsupported: "This browser can't receive push notifications.",
  pushFailed: "Couldn't turn on push. Please try again.",
  pushOffline: "Not connected to your computer. Try again later.",
  pushRejected: "Your computer didn't accept it. Please try again.",
  albumFailed: "Couldn't open your photos",
  sentTo: (who, n) => `Sent to ${who}${n > 1 ? ` · ${n} photos` : ""}`,
};

export const ja: Text = {
  tabWaiting: "対応待ち",
  tabAll: "すべて",
  tabSettings: "設定",
  bannerConflictTitle: "2 つの agent が同じファイルを編集中",
  bannerWaitingTitle: (who) => `${who} があなたを待っています`,
  bannerWaitingBody: (branch) => `${branch} を GitHub に push してよいか確認を待っています`,
  bannerConflictBody: (p, a, b) => `${p} の ${a} と ${b} がどちらも編集中:`,
  reconnecting: "パソコンに再接続しています…",
  connecting: "パソコンに接続しています…",
  waitingSummary: (n, d) => (n && d ? `agent ${n} 個・委任 ${d} 件が待っています` : n ? `agent ${n} 個があなたを待っています` : `委任 ${d} 件が承認待ち`),
  connectingTo: (name) => `${name} に接続中…`,
  reconnectingTo: (name) => `${name} に再接続中…`,
  connectedTo: (name) => `${name} に接続済み`,
  loading: "パソコンに接続しています…",
  lastOne: "これで最後です",
  swipeHint: "スワイプ = 後回し(いちばん後ろへ)",
  externalNote: "gtree のターミナルで動いていないため、スマホでは見るだけです。パソコンで対応してください",
  answerInTerminal: "ターミナルで答える",
  delegate: "委任",
  delegateFrom: (from) => `依頼元:${from}`,
  someAgent: "不明な agent",
  justStopped: "止まったばかり",
  waitedMin: (n) => `${n} 分待機中`,
  risky: "リスクあり",
  truncated: "…長すぎて先頭が表示されていません。全体はターミナルで確認してください",
  imagesChanged: (n) => `画像 ${n} 枚を変更`,
  filesChanged: (n) => `ファイル ${n} 個を変更`,
  allChanges: "すべての変更",
  openTerminal: "ターミナルを開く",
  openChat: "会話を開く",
  sendPhoto: "画像を送る",
  delegateTask: "依頼する作業",
  delegateSend: "送るメッセージ",
  delegateConfirm: "確認してほしいこと",
  delegateInterrupt: "承認すると、パソコンが代わりに Esc を押してこのターンを中断します。",
  delegateNote: "承認後はパソコンの gtree が実行します。「今後は確認しない」はパソコンでのみ選べます。",
  allClear: "すべて対応済み",
  allClearBody: "agent がまた止まってあなたを待つと、このスマホに通知が届きます。",
  handledToday: (n) => `今日はスマホで ${n} 件対応しました。`,
  seeAll: "すべての agent を見る",
  allClearBodyApp: "agent がまた止まってあなたを待つと、ここに表示されます。",
  ago: (s) => (s < 90 ? "さっき" : s < 3600 ? `${Math.round(s / 60)} 分前` : s < 86400 ? `${Math.round(s / 3600)} 時間前` : `${Math.round(s / 86400)} 日前`),
  staleConnecting: (ago, name) => `${ago}の状態 · ${name} に接続中…`,
  staleOffline: (ago, name) => `${name} につながりません · ${ago}の状態です`,
  notYetConnected: "まだパソコンにつながっていません。つながれば回答できます",
  workingTitle: (n) => `作業中 · ${n}`,
  moreWorking: (n) => `ほか ${n} 件が作業中`,
  delivered: (who) => (who ? `届きました · ${who}` : "届きました"),
  sending: (who) => (who ? `送信中… · ${who}` : "送信中…"),
  notDelivered: (who) => (who ? `${who} に届きませんでした。カードを戻しました` : "届きませんでした。カードを戻しました"),
  allSummary: (w, k, i) => `待機 ${w} · 作業中 ${k} · アイドル ${i}`,
  noAgents: "パソコンの gtree で動いている agent はまだありません。",
  notInGtree: "gtree のターミナルにないため、スマホでは状態しか見られません",
  simulator: "使用中のシミュレーター",
  statusWaiting: "あなた待ち",
  statusWorking: "作業中",
  statusIdle: "アイドル",
  gotAnswer: "回答を受け取りました",
  continuing: (c) => `作業を再開 · 「${c}」を選択`,
  waitNote: (f) => `相手が ${f} を直し終わるまで待つよう伝えました`,
  newSession: (task) => `新しいセッション:${task}`,
  dOpen: (to, p) => `${to} で ${p} を起動して作業させたい`,
  dSend: (to, p) => `${to} の ${p} にメッセージを送りたい`,
  dInterrupt: (to, p) => `${to} の ${p} を止めたい`,
  dApprove: "確認してほしいことがあります",
  dUnverified: "どの agent からのリクエストか gtree で判別できません。内容をよく確認してから承認してください。",
  approveStart: "承認して開始",
  approveStop: "承認して停止",
  approve: "承認",
  deny: "拒否",
  denyHintDelegate: "拒否したことが相手に伝わります",
  denyHint: "別のやり方を考えてもらう",
  allow: "許可",
  alwaysAllow: "今後この種類は許可",
  askRun: "コマンドを実行したい",
  askEdit: "ファイルを変更したい",
  askNod: "確認待ち",
  askQuestion: "質問があります",
  stopSub: (k) =>
    ({ usage_limit: "上限到達", network: "ネットが切れて途中で停止", auth_expired: "ログインの期限切れ", account_unavailable: "アカウントが一時的に使えません", context_too_long: "会話が長すぎて停止" } as Record<string, string>)[k] ??
    "向こうでエラー、停止",
  stopHow: (k) =>
    ({
      usage_limit: "回復したら「続けて」と伝えてください",
      network: "ネットが戻ったら「続けて」と伝えてください",
      auth_expired: "このターミナルで /login と入力",
      account_unavailable: "AI のアカウントかプロバイダ設定を確認してください",
      context_too_long: "/compact と入力して「続けて」、または新しく開く",
    } as Record<string, string>)[k] ?? "「続けて」と伝えて再試行",
  stopBackAt: (c) => `${c} に回復`,
  stopBackTomorrow: (c) => `明日 ${c} に回復`,
  stopBackOn: (m, d, c) => `${m}月${d}日 ${c} に回復`,
  riskDelete: "このコマンドはファイルを削除します",
  riskPush: "このコマンドはコミットをリモートに push します(他の人にも見えます)",
  riskDiscard: "このコマンドは未コミットの変更やブランチを破棄します",
  riskDepsPublish: "このコマンドはパッケージをインストール・更新・公開します",
  riskDepsUninstall: "このコマンドはパッケージをインストール・削除します",
  riskSoftware: "このコマンドはソフトウェアをインストール・削除します",
  riskDeps: "このコマンドはパッケージをインストールします",
  riskCi: "CI の設定に関わる操作です",
  riskDeploy: "デプロイに関わる操作です",
  riskCurlSh: "このコマンドはスクリプトをダウンロードしてそのまま実行します",
  riskSudo: "このコマンドには管理者権限が必要です",
  riskPerms: "このコマンドはファイル権限やディスクをまとめて変更します",
  pushDenied: "通知がオフになっています。システム設定でこのサイトの通知を許可してから、もう一度オンにしてください。",
  pushDismissed: "通知が許可されなかったため、プッシュはオフのままです。",
  pushUnsupported: "このブラウザはプッシュ通知を受け取れません。",
  pushFailed: "プッシュをオンにできませんでした。もう一度お試しください。",
  pushOffline: "パソコンに接続できません。しばらくしてからお試しください。",
  pushRejected: "パソコンが受け付けませんでした。もう一度お試しください。",
  albumFailed: "写真を開けませんでした",
  sentTo: (who, n) => `${who} に送信しました${n > 1 ? ` · ${n} 枚` : ""}`,
};

export const zh: Text = {
  tabWaiting: "等你",
  tabAll: "全部",
  tabSettings: "设置",
  bannerConflictTitle: "两个 agent 在改同一个文件",
  bannerWaitingTitle: (who) => `${who} 在等你`,
  bannerWaitingBody: (branch) => `它要把 ${branch} 推到 GitHub,等你点头`,
  bannerConflictBody: (p, a, b) => `${p} 的 ${a} 和 ${b} 都在改 `,
  reconnecting: "正在重新连接电脑…",
  connecting: "正在接上电脑…",
  waitingSummary: (n, d) => (n && d ? `${n} 个 agent、${d} 个委派在等你` : n ? `${n} 个 agent 在等你` : `${d} 个委派等你批准`),
  connectingTo: (name) => `正在连接 ${name}…`,
  reconnectingTo: (name) => `正在重新连接 ${name}…`,
  connectedTo: (name) => `已连到 ${name}`,
  loading: "正在接上电脑…",
  lastOne: "这是最后一个了",
  swipeHint: "滑走 = 先放一放,排到最后",
  externalNote: "它不在 gtree 的终端里,手机上只能看,请在电脑上处理",
  answerInTerminal: "去终端里回答",
  delegate: "委派",
  delegateFrom: (from) => `来自 ${from}`,
  someAgent: "某个 agent",
  justStopped: "刚停下来",
  waitedMin: (n) => `等了 ${n} 分钟`,
  risky: "有风险",
  truncated: "…前面还有,太长没显示全。要看整条去终端",
  imagesChanged: (n) => `这次改了 ${n} 张图`,
  filesChanged: (n) => `它改了 ${n} 个文件`,
  allChanges: "全部改动",
  openTerminal: "打开它的终端",
  openChat: "看对话",
  sendPhoto: "发图片给它",
  delegateTask: "交给它的任务",
  delegateSend: "要发给它的话",
  delegateConfirm: "要你确认的事",
  delegateInterrupt: "批准后电脑会替它按一下 Esc,打断它这一轮。",
  delegateNote: "批准后由电脑上的 gtree 去做。「以后不再问」只能在电脑上选。",
  allClear: "都处理完了",
  allClearBody: "哪个 agent 再停下来等你,会推送到这台手机。",
  handledToday: (n) => `今天在手机上处理了 ${n} 个。`,
  seeAll: "看看全部 agent",
  allClearBodyApp: "哪个 agent 再停下来等你,会出现在这里。",
  ago: (s) => (s < 90 ? "刚才" : s < 3600 ? `${Math.round(s / 60)} 分钟前` : s < 86400 ? `${Math.round(s / 3600)} 小时前` : `${Math.round(s / 86400)} 天前`),
  staleConnecting: (ago, name) => `${ago}的样子 · 正在接上 ${name}…`,
  staleOffline: (ago, name) => `没接上 ${name} · 显示的是${ago}的样子`,
  notYetConnected: "还没接上电脑,接上就能答",
  workingTitle: (n) => `在干活 · ${n}`,
  moreWorking: (n) => `还有 ${n} 个在干活`,
  delivered: (who) => (who ? `已送到 · ${who}` : "已送到"),
  sending: (who) => (who ? `正在送… · ${who}` : "正在送…"),
  notDelivered: (who) => (who ? `没送到 ${who},卡片放回来了` : "没送到,卡片放回来了"),
  allSummary: (w, k, i) => `${w} 个在等你 · ${k} 个在干活 · ${i} 个空闲`,
  noAgents: "电脑上的 gtree 里还没有 agent 在跑。",
  notInGtree: "它不在 gtree 的终端里,手机上只能看状态",
  simulator: "它在用的模拟器",
  statusWaiting: "在等你",
  statusWorking: "在干活",
  statusIdle: "空闲",
  gotAnswer: "已收到你的回答",
  continuing: (c) => `继续干活 · 你选了「${c}」`,
  waitNote: (f) => `你让它等对方改完 ${f} 再动`,
  newSession: (task) => `刚开的会话:${task}`,
  dOpen: (to, p) => `要在 ${to} 开 ${p} 干活`,
  dSend: (to, p) => `要给 ${to} 的 ${p} 发一段话`,
  dInterrupt: (to, p) => `要叫停 ${to} 的 ${p}`,
  dApprove: "要你确认一件事",
  dUnverified: "gtree 认不出是哪个 agent 发的请求,看清楚内容再批准。",
  approveStart: "批准并开始",
  approveStop: "批准叫停",
  approve: "批准",
  deny: "拒绝",
  denyHintDelegate: "它会知道你没同意",
  denyHint: "告诉它换个做法",
  allow: "允许",
  alwaysAllow: "以后这类都允许",
  askRun: "要执行命令",
  askEdit: "要修改文件",
  askNod: "要你点头",
  askQuestion: "它在问你",
  stopSub: (k) =>
    ({ usage_limit: "额度用完", network: "网断了,停在半路", auth_expired: "登录过期了", account_unavailable: "账号暂时用不了", context_too_long: "对话太长,停下了" } as Record<string, string>)[k] ?? "那边出错,停下了",
  stopHow: (k) =>
    ({
      usage_limit: "恢复后对它说「继续」",
      network: "网络好了对它说「继续」",
      auth_expired: "在这个终端里输入 /login",
      account_unavailable: "检查 AI 账号或供应商设置",
      context_too_long: "输入 /compact 后说「继续」,或新开一个",
    } as Record<string, string>)[k] ?? "对它说「继续」再试一次",
  stopBackAt: (c) => `${c} 恢复`,
  stopBackTomorrow: (c) => `明天 ${c} 恢复`,
  stopBackOn: (m, d, c) => `${m}月${d}日 ${c} 恢复`,
  riskDelete: "这条命令会删除文件",
  riskPush: "这条命令会把提交推送到远程仓库,别人能看到",
  riskDiscard: "这条命令会丢掉没提交的改动或分支",
  riskDepsPublish: "这条命令会安装、更新或发布依赖包",
  riskDepsUninstall: "这条命令会安装或卸载依赖包",
  riskSoftware: "这条命令会安装或卸载软件",
  riskDeps: "这条命令会安装依赖包",
  riskCi: "这件事涉及 CI 配置",
  riskDeploy: "这件事涉及部署",
  riskCurlSh: "这条命令会下载一段脚本并直接运行",
  riskSudo: "这条命令要管理员权限",
  riskPerms: "这条命令会批量改动文件权限或磁盘",
  pushDenied: "通知权限被关了。到系统设置里给这个网页打开通知,再回来开。",
  pushDismissed: "没有允许通知,推送没开。",
  pushUnsupported: "这个浏览器收不了推送。",
  pushFailed: "推送没开成,请再试一次。",
  pushOffline: "没连上电脑,稍后再试。",
  pushRejected: "电脑没收下,请再试一次。",
  albumFailed: "没能打开相册",
  sentTo: (who, n) => `已发给 ${who}${n > 1 ? ` · ${n} 张` : ""}`,
};
