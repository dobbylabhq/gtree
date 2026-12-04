// 设置页的文字(pages/Settings.tsx)。加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
export interface Text {
  title: string;
  computer: string;
  /** 演示里的电脑名 */
  demoComputer: string;
  routeLan: string;
  routeTailscale: string;
  routeRelay: string;
  reconnecting: string;
  demoConn: string;
  codeStays: string;
  switchBack: (name: string) => string;
  disconnect: string;
  disconnectTitle: string;
  disconnectBody: string;
  disconnectBtn: string;
  language: string;
  langAuto: string;
  push: string;
  pushWaiting: string;
  pushConflict: string;
  pushDone: string;
  e2eNote: string;
  protoSection: string;
  simPushWaiting: string;
  simPushConflict: string;
  resetCards: string;
  toGuide: string;
  protoNote: string;
  pushRemoteLabel: string;
  pushChecking: string;
  whyIosHome: string;
  whyInsecure: string;
  whyNone: string;
  whyNohost: string;
  whyComputer: string;
  pushDenied: string;
  pushOkNote: string;
}

export const en: Text = {
  title: "Settings",
  computer: "Computer",
  demoComputer: "MacBook Pro",
  routeLan: "Connected · local network",
  routeTailscale: "Connected · Tailscale",
  routeRelay: "Connected · relay (switches to direct when you're back on the same network)",
  reconnecting: "Reconnecting…",
  demoConn: "Connected · works from any network · 42 ms",
  codeStays: "Code stays on the computer; the phone only sees the screen and changes",
  switchBack: (n) => `Switch back to “${n}”`,
  disconnect: "Disconnect this computer",
  disconnectTitle: "Disconnect this computer?",
  disconnectBody: "To reconnect, you'll need to scan the code on the computer again. Code, agents and conversations on the computer aren't affected; no work is lost.",
  disconnectBtn: "Disconnect",
  language: "Language",
  langAuto: "Same as phone",
  push: "Notifications",
  pushWaiting: "An agent stops and waits for you",
  pushConflict: "Two agents edit the same file",
  pushDone: "Each time a task finishes",
  e2eNote: "The connection between phone and computer is end-to-end encrypted; even the relay can't see the content. Changes and assigning work aren't in this version yet.",
  protoSection: "Prototype only · not in the real app",
  simPushWaiting: "Simulate a notification: pricing-v2 is waiting",
  simPushConflict: "Simulate a notification: two agents edit one file",
  resetCards: "Reset the “Waiting” cards",
  toGuide: "Back to the intro (another computer / rescan)",
  protoNote: "This is an interactive prototype: projects, agents, terminals and changes are all fake, and no button touches a real computer. The same code runs in the browser and on iOS.",
  pushRemoteLabel: "Notify me when an agent is waiting",
  pushChecking: "Checking whether this phone can receive notifications…",
  whyIosHome: "On iPhone, add this page to your Home Screen first: tap Share at the bottom of Safari → “Add to Home Screen”, then open gtree from the Home Screen icon. It connects to this computer right away; turn notifications on there.",
  whyInsecure: "Browsers don't allow notifications over a direct local / Tailscale connection. Turn on “Relay server” in the computer's settings and connect with the relay QR code.",
  whyNone: "This browser can't receive notifications. On Android use Chrome; on iPhone use Safari and add the page to your Home Screen.",
  whyNohost: "This version of the app can't receive notifications yet.",
  whyComputer: "gtree on the computer is too old to send notifications. Update gtree on the computer first.",
  pushDenied: "Notifications are turned off. Allow them for this page in system settings, then come back.",
  pushOkNote: "When an agent needs permission, asks a question or a delegation needs approval, the computer notifies you; not while you're looking at the phone. Tap a notification to open that card.",
};

export const ja: Text = {
  title: "設定",
  computer: "パソコン",
  demoComputer: "MacBook Pro",
  routeLan: "接続中 · LAN 経由",
  routeTailscale: "接続中 · Tailscale 経由",
  routeRelay: "接続中 · 中継サーバー経由(同じネットワークに戻ると自動で直接接続に切り替わります)",
  reconnecting: "再接続しています…",
  demoConn: "接続中 · 別のネットワークからも接続可 · 42 ms",
  codeStays: "コードはパソコンにだけあり、スマホには画面と変更だけが届きます",
  switchBack: (n) => `「${n}」に戻す`,
  disconnect: "このパソコンとの接続を解除",
  disconnectTitle: "このパソコンとの接続を解除しますか?",
  disconnectBody: "もう一度つなぐには、パソコンでコードを読み取り直す必要があります。パソコン上のコード・agent・会話はそのままで、作業は失われません。",
  disconnectBtn: "解除",
  language: "言語",
  langAuto: "スマホの設定に合わせる",
  push: "通知",
  pushWaiting: "agent が止まってあなたを待っているとき",
  pushConflict: "2 つの agent が同じファイルを変更したとき",
  pushDone: "作業がひとつ終わるたび",
  e2eNote: "スマホとパソコンの間はエンドツーエンドで暗号化されており、中継サーバーにも内容は見えません。変更の確認や作業の依頼はこのバージョンではまだ使えません。",
  protoSection: "プロトタイプのみ · 実際のアプリにはありません",
  simPushWaiting: "通知を試す:pricing-v2 が待っています",
  simPushConflict: "通知を試す:2 つの agent が同じファイルを変更中",
  resetCards: "「待機中」のカードを最初の状態に戻す",
  toGuide: "最初の画面に戻る(別のパソコン / 読み取り直し)",
  protoNote: "これは操作できるプロトタイプです。プロジェクト・agent・ターミナル・変更はすべて架空のデータで、ボタンを押しても実際のパソコンには影響しません。同じコードがブラウザと iOS の両方で動いています。",
  pushRemoteLabel: "agent が待っているときに通知",
  pushChecking: "このスマホで通知を受け取れるか確認しています…",
  whyIosHome: "iPhone では、まずこのページをホーム画面に追加してください。Safari 下部の共有ボタン →「ホーム画面に追加」をタップし、ホーム画面の gtree アイコンから開くとこのパソコンにすぐつながります。通知はそこでオンにします。",
  whyInsecure: "LAN / Tailscale で直接つないでいるとき、ブラウザは通知を許可しません。パソコンの設定で「中継サーバー」をオンにし、中継の QR コードで接続するとオンにできます。",
  whyNone: "このブラウザでは通知を受け取れません。Android は Chrome、iPhone は Safari でホーム画面に追加して使ってください。",
  whyNohost: "このバージョンのアプリはまだ通知を受け取れません。",
  whyComputer: "パソコンの gtree が古く、まだ通知を送れません。先にパソコンの gtree を更新してください。",
  pushDenied: "通知の許可がオフになっています。システム設定でこのページの通知を許可してから、もう一度オンにしてください。",
  pushOkNote: "許可の確認・質問・委任の承認であなたを待っているとき、パソコンから直接通知が届きます。スマホで見ている間は通知しません。通知をタップするとそのカードが開きます。",
};

export const zh: Text = {
  title: "设置",
  computer: "电脑",
  demoComputer: "MacBook Pro",
  routeLan: "已连接 · 经局域网",
  routeTailscale: "已连接 · 经 Tailscale",
  routeRelay: "已连接 · 经中继(回到同一个网络会自动换成直连)",
  reconnecting: "正在重新连接…",
  demoConn: "已连接 · 不在同一个网络也能连 · 42 ms",
  codeStays: "代码只在电脑上,手机只看画面和改动",
  switchBack: (n) => `切回「${n}」`,
  disconnect: "断开这台电脑",
  disconnectTitle: "断开这台电脑?",
  disconnectBody: "断开后要在电脑上重新扫码才能再连上。电脑上的代码、agent 和对话都不受影响,不会丢任何工作。",
  disconnectBtn: "断开",
  language: "语言",
  langAuto: "跟随手机",
  push: "推送",
  pushWaiting: "有 agent 停下来等你",
  pushConflict: "两个 agent 改到同一个文件",
  pushDone: "每次做完一件事",
  e2eNote: "手机和电脑之间的连接是端到端加密的,经中继时中继也看不到内容。改动、派活这些这一版还没有。",
  protoSection: "仅原型 · 真 App 里没有这一节",
  simPushWaiting: "模拟一条推送:pricing-v2 在等你",
  simPushConflict: "模拟一条推送:两个 agent 在改同一个文件",
  resetCards: "把「等你」的卡片恢复成一开始的样子",
  toGuide: "回到引导页(换一台电脑 / 重新扫码)",
  protoNote: "这是交互原型,里面的项目、agent、终端和改动都是假数据,按钮不会碰到任何真实的电脑。同一份代码同时跑在浏览器和 iOS 上。",
  pushRemoteLabel: "有 agent 停下来等你时推送",
  pushChecking: "正在看这台手机能不能收推送…",
  whyIosHome: "iPhone 上要先把这个网页添加到主屏幕:点 Safari 底部的分享按钮 →「添加到主屏幕」,再从主屏幕的 gtree 图标打开 —— 打开就直接连上这台电脑,在那里开推送。",
  whyInsecure: "局域网 / Tailscale 直连时浏览器不给推送。在电脑设置里打开「中继」,用中继的二维码连接后就能开。",
  whyNone: "这个浏览器收不了推送。安卓用 Chrome,iPhone 用 Safari 并添加到主屏幕。",
  whyNohost: "这一版的 App 还收不了推送。",
  whyComputer: "电脑上的 gtree 版本太旧,还不能推送。先更新电脑上的 gtree。",
  pushDenied: "通知权限被关了。到系统设置里给这个网页打开通知,再回来开。",
  pushOkNote: "等你授权、问你问题、委派等你批准时,电脑直接推过来;手机正开着看时不推。点通知直达那张卡。",
};
