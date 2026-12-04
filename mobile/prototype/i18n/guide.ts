// 引导 / 配对 / 换电脑页的文字(pages/Guide.tsx)。加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
export interface Text {
  pasteEmpty: string;
  badkeyTitle: string;
  badkeyBody: string;
  desktopOldTitle: string;
  desktopOldBody: string;
  phoneOldTitle: string;
  phoneOldBody: string;
  title: string;
  body: string;
  relayHint: string;
  retry: string;
  paste: string;
  demo: string;
  demoNote: string;
  /** 换电脑 */
  oldComputer: string;
  switchTitle: string;
  switchBody: (old: string, via: string) => string;
  switchWarn: string;
  switchKeep: (old: string) => string;
  switchAccept: string;
  switchNote: string;
  /** 配对 */
  deniedTitle: string;
  limitedTitle: string;
  pendingTitle: string;
  deniedBody: (pc: string) => string;
  limitedBody: (pc: string) => string;
  pendingBody: (pc: string) => string;
  checkCode: string;
  pairRetry: string;
  /** App 里(没有网页的地址栏、不能「添加到主屏幕」):按「App / 网页」分别给的说法 */
  app: {
    body: string;
    relayHint: string;
    /** 主按钮:扫电脑上的二维码(用系统相机扫,扫到 gtree:// 链接就打开 App) */
    scan: string;
    scanSteps: string;
    phoneOldTitle: string;
    phoneOldBody: string;
  };
  /** 扫到 / 粘贴的链接认不出来 */
  linkUnknown: string;
}

export const en: Text = {
  pasteEmpty: "No connection link on the clipboard. Tap “Copy” in the computer's settings first.",
  badkeyTitle: "Wrong connection code. Scan again",
  badkeyBody: "The code on the computer may have been regenerated. In gtree on the computer, open Settings → Remote access and scan the QR code again.",
  desktopOldTitle: "gtree on the computer is too old",
  desktopOldBody: "This phone page is newer than gtree on the computer, so they can't talk. In gtree on the computer, open Settings and tap “Check for updates”, then tap “Try again”.",
  phoneOldTitle: "This page is out of date. Scan again to pair",
  phoneOldBody: "gtree on the computer is newer than this page. Scan the QR code on the computer again to open the latest page (if you use the app, update it).",
  title: "Connect your computer",
  body: "In gtree on the computer, open Settings → Remote access and scan the QR code with your phone's camera. Then, when an agent stops to wait for you, you can handle it from your phone.",
  relayHint: "Not on the same network? Turn on “Relay server” on the computer.",
  retry: "Try again",
  paste: "Paste connection link",
  demo: "Try the demo",
  demoNote: "The demo uses fake data and never touches your computer",
  oldComputer: "the previous computer",
  switchTitle: "Switch to another computer?",
  switchBody: (old, via) => `This link disconnects the phone from “${old}” and connects it to another computer (via ${via}).`,
  switchWarn: "If you didn't just scan the code or copy the link on your own computer, don't switch: a link from someone else can connect you to their computer and show fake permission requests.",
  switchKeep: (old) => `Stay with “${old}”`,
  switchAccept: "Switch to the new computer",
  switchNote: "You can switch back in Settings later",
  deniedTitle: "The computer declined the connection",
  limitedTitle: "Too many requests. Try again later",
  pendingTitle: "Tap “Allow” on the computer",
  deniedBody: (pc) => `gtree on ${pc} didn't allow this phone. If it's your phone, tap “Request again” and then “Allow” in the prompt on the computer.`,
  limitedBody: (pc) => `gtree on ${pc} got too many new-phone requests in the last 10 minutes, so it stopped showing prompts for safety. This page retries automatically; nothing to do.`,
  pendingBody: (pc) => `gtree on ${pc} is showing “A new phone wants to connect”. Check that the code below matches the one on the computer, then tap “Allow”. This page continues automatically.`,
  checkCode: "Verification code",
  pairRetry: "Request again",
  app: {
    body: "In gtree on the computer, open Settings → Remote access and scan the QR code with the iPhone camera: it opens this app and pairs. You pair once; after that the app finds the computer by itself.",
    relayHint: "Not on the same network? Also turn on “Relay server” on the computer; the app uses whichever way gets through.",
    scan: "Scan the QR code on the computer",
    scanSteps: "Open the iPhone Camera, point it at the QR code in Settings → Remote access on the computer, then tap “Open in gtree”.",
    phoneOldTitle: "This app is out of date",
    phoneOldBody: "gtree on the computer is newer than this app. Update the app (TestFlight / App Store), then open it again.",
  },
  linkUnknown: "Couldn't read this link. Scan the QR code in the computer's Settings → Remote access again.",
};

export const ja: Text = {
  pasteEmpty: "クリップボードに接続リンクがありません。先にパソコンの設定で「コピー」をタップしてください。",
  badkeyTitle: "接続コードが違います。読み取り直してください",
  badkeyBody: "パソコンの接続コードが作り直された可能性があります。パソコンの gtree で「設定 → リモートアクセス」を開き、もう一度 QR コードを読み取ってください。",
  desktopOldTitle: "パソコンの gtree が古すぎます",
  desktopOldBody: "このページがパソコンの gtree より新しいため、通信できません。パソコンの gtree で「設定」を開いて「アップデートを確認」し、更新後に「もう一度試す」をタップしてください。",
  phoneOldTitle: "このページが古くなっています。読み取り直してください",
  phoneOldBody: "パソコンの gtree がこのページより新しくなっています。パソコンの QR コードをもう一度読み取って最新のページを開いてください(アプリの場合は最新版に更新してください)。",
  title: "パソコンとつなぐ",
  body: "パソコンの gtree で「設定 → リモートアクセス」を開き、スマホのカメラで QR コードを読み取ってください。agent が止まってあなたを待っているとき、スマホから対応できるようになります。",
  relayHint: "同じネットワークにいなくても、パソコンで「中継サーバー」をオンにすれば接続できます。",
  retry: "もう一度試す",
  paste: "接続リンクを貼り付け",
  demo: "デモを見る",
  demoNote: "デモは架空のデータで、パソコンには一切触れません",
  oldComputer: "前のパソコン",
  switchTitle: "別のパソコンに切り替えますか?",
  switchBody: (old, via) => `このリンクを開くと、スマホは「${old}」から切断され、別のパソコン(${via} 経由)に接続します。`,
  switchWarn: "自分のパソコンでいま読み取ったコードやコピーしたリンクでなければ、切り替えないでください。他人から届いたリンクだと、その人のパソコンにつながり、偽の許可リクエストが表示されるおそれがあります。",
  switchKeep: (old) => `「${old}」のままにする`,
  switchAccept: "新しいパソコンに切り替える",
  switchNote: "切り替えた後も、設定から元のパソコンに戻せます",
  deniedTitle: "パソコンが接続を拒否しました",
  limitedTitle: "リクエストが多すぎます。しばらくお待ちください",
  pendingTitle: "パソコンで「許可」をタップしてください",
  deniedBody: (pc) => `${pc} の gtree はこのスマホを許可しませんでした。自分のスマホなら「もう一度リクエスト」をタップし、パソコンに出る確認で「許可」を選んでください。`,
  limitedBody: (pc) => `${pc} の gtree は直近 10 分間に新しいスマホからの接続リクエストを多く受けたため、安全のため確認の表示を一時停止しています。自動で再試行するので、操作は不要です。`,
  pendingBody: (pc) => `${pc} の gtree に「新しいスマホが接続しようとしています」と表示されています。下の確認コードがパソコンと同じか確かめてから「許可」を押してください。許可されると自動で進みます。`,
  checkCode: "確認コード",
  pairRetry: "もう一度リクエスト",
  app: {
    body: "パソコンの gtree で「設定 → リモートアクセス」を開き、iPhone のカメラで QR コードを読み取ると、このアプリが開いてペアリングします。ペアリングは一度だけで、その後はアプリが自分でパソコンを見つけます。",
    relayHint: "同じネットワークにいないときは、パソコンで「中継サーバー」もオンにしてください。アプリがつながる経路を自動で使います。",
    scan: "パソコンの QR コードを読み取る",
    scanSteps: "iPhone の「カメラ」を開き、パソコンの「設定 → リモートアクセス」の QR コードに向けて、表示される「gtree で開く」をタップします。",
    phoneOldTitle: "このアプリが古くなっています",
    phoneOldBody: "パソコンの gtree がこのアプリより新しくなっています。アプリを更新(TestFlight / App Store)してから開き直してください。",
  },
  linkUnknown: "このリンクを読み取れませんでした。パソコンの「設定 → リモートアクセス」の QR コードをもう一度読み取ってください。",
};

export const zh: Text = {
  pasteEmpty: "剪贴板里没有连接地址。先在电脑设置里点「复制」",
  badkeyTitle: "连接码不对,请重新扫码",
  badkeyBody: "电脑上的连接码可能已经重新生成了。在电脑的 gtree 里打开「设置 → 远程访问」,用手机再扫一次二维码。",
  desktopOldTitle: "电脑上的 gtree 版本太旧",
  desktopOldBody: "这个手机页面比电脑上的 gtree 新,两边说不到一起。在电脑的 gtree 里打开「设置」点「检查更新」,升级后点「再试一次」。",
  phoneOldTitle: "这台手机的网页太旧,请重新扫码配对",
  phoneOldBody: "电脑上的 gtree 比这个页面新。重新扫一次电脑上的二维码打开最新的页面(App 请更新到最新版)。",
  title: "连接你的电脑",
  body: "在电脑的 gtree 里打开「设置 → 远程访问」,用手机相机扫那个二维码。之后 agent 停下来等你时,在手机上就能处理。",
  relayHint: "不在同一个网络时,电脑上打开「中继」也能连。",
  retry: "再试一次",
  paste: "粘贴连接地址",
  demo: "先看看演示",
  demoNote: "演示里都是假数据,不会碰到你的电脑",
  oldComputer: "原来的电脑",
  switchTitle: "要换一台电脑连吗?",
  switchBody: (old, via) => `这个链接会让手机不再连「${old}」,改连另一台电脑(经 ${via})。`,
  switchWarn: "如果不是你自己刚在电脑上扫的码 / 复制的地址,别换:别人发来的链接能让你连到他的电脑,看到假的授权请求。",
  switchKeep: (old) => `继续连「${old}」`,
  switchAccept: "换到新电脑",
  switchNote: "换了之后,设置里可以切回原来那台",
  deniedTitle: "这台电脑拒绝了连接",
  limitedTitle: "电脑那边请求太多,稍后再试",
  pendingTitle: "请在电脑上点「允许」",
  deniedBody: (pc) => `${pc} 上的 gtree 没有允许这台手机。如果是你自己的手机,点「重新请求」,再在电脑弹出的提示里点「允许」。`,
  limitedBody: (pc) => `${pc} 上的 gtree 最近 10 分钟收到了太多新手机的连接请求,为了安全暂时不再弹提示。这里会自动重试,不用操作。`,
  pendingBody: (pc) => `${pc} 上的 gtree 弹出了「有一台新手机想连接」,核对下面的校验码和电脑上的一样,再点「允许」,这里会自动进入。`,
  checkCode: "校验码",
  pairRetry: "重新请求",
  app: {
    body: "在电脑的 gtree 里打开「设置 → 远程访问」,用 iPhone 相机扫那个二维码,会打开这个 App 完成配对。配对一次就行,之后 App 自己找到电脑。",
    relayHint: "不在同一个网络时,电脑上把「中继」也打开,App 会自己用能通的那条路。",
    scan: "扫电脑上的二维码",
    scanSteps: "打开 iPhone 的「相机」,对准电脑上「设置 → 远程访问」里的二维码,点弹出的「在 gtree 中打开」。",
    phoneOldTitle: "这个 App 太旧了",
    phoneOldBody: "电脑上的 gtree 比这个 App 新。把 App 更新到最新版(TestFlight / App Store)后再打开。",
  },
  linkUnknown: "这个链接认不出来。在电脑「设置 → 远程访问」里重新扫一次二维码。",
};
