// 连接、配对、连不上的原因(remote/boot.ts、remote/diagnose.ts)。加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
// 不引任何东西:diagnose 的测试直接打包这个文件检查三种语言都齐。

/** 连不上的原因(和 remote/diagnose.ts 的 Reason 一一对应) */
export interface Reasons {
  phone_offline: string;
  computer_unreachable: string;
  tailscale_unreachable: string;
  relay_unreachable: string;
  computer_offline: string;
  computer_slow: string;
  computer_up: string;
}

export interface Text {
  reasons: Reasons;
  prevComputer: string;
  delegateHandled: string;
  notWaiting: string;
  delegateHandledOnComputer: string;
  promptChanged: string;
  notInGtree: string;
  badKey: string;
  sendFailed: string;
  homeScreenHint: string;
  /** 路的名字(细提示、连不上的原因里用) */
  routeName: { lan: string; tailscale: string; relay: string };
  /** 连上时顶上的细提示:「直连 · 局域网」「经中继」 */
  via: (kind: "lan" | "tailscale" | "relay") => string;
  /** 后台换了路:「已切到直连 · 局域网」「已改走中继」 */
  switchedTo: (kind: "lan" | "tailscale" | "relay") => string;
  /** 连不上时顶上细提示点开前的那句 / 点开后的标题 */
  whyTap: string;
  whyTitle: string;
  fileUnsupported: string;
  fileForbidden: string;
  fileNotFound: string;
  fileOffline: string;
  fileFailed: string;
}

export const en: Text = {
  reasons: {
    phone_offline: "Your phone is offline. It reconnects once Wi-Fi or mobile data is back.",
    computer_unreachable: "Can't find the computer. Phone and computer need the same Wi-Fi (office networks often isolate devices; use the relay instead), the computer must be awake, and gtree open with Remote access on.",
    tailscale_unreachable: "Can't reach the computer over Tailscale. Turn on Tailscale on the phone and sign in to the same account as the computer; keep the computer awake with gtree open.",
    relay_unreachable: "Can't reach the relay server. The phone's network may be unstable, or this network blocks the relay.",
    computer_offline: "The computer isn't connected to the relay. It may be asleep or offline, gtree may be closed, or the relay is off in Remote access.",
    computer_slow: "The computer didn't respond in time. It may be busy or the network is slow. Retrying.",
    computer_up: "The computer is online, but the encrypted connection didn't come up. gtree may be restarting or too old; update it and try again.",
  },
  prevComputer: "Previous computer",
  delegateHandled: "This delegation was already handled",
  notWaiting: "It's no longer waiting for you",
  delegateHandledOnComputer: "This delegation was already handled on the computer",
  promptChanged: "The screen on the computer changed, so nothing was pressed. Check the latest",
  notInGtree: "This session isn't in a gtree terminal. Handle it on the computer",
  badKey: "Wrong connection code. Scan again",
  sendFailed: "Didn't go through. Tap again",
  homeScreenHint: "Tap Share → “Add to Home Screen”. Opening from the icon connects right away and gets notifications",
  routeName: { lan: "Local network", tailscale: "Tailscale", relay: "Relay" },
  via: (k) => (k === "relay" ? "Connected via relay" : `Direct · ${k === "lan" ? "local network" : "Tailscale"}`),
  switchedTo: (k) => (k === "relay" ? "Direct connection lost, now via relay" : `Switched to direct · ${k === "lan" ? "local network" : "Tailscale"}`),
  whyTap: "Why?",
  whyTitle: "What each way says",
  fileUnsupported: "This kind of file can't be opened on the phone yet",
  fileForbidden: "No permission to open files in this location",
  fileNotFound: "File not found on the computer",
  fileOffline: "Not connected to the computer. Try again later",
  fileFailed: "Couldn't open this image",
};

export const ja: Text = {
  reasons: {
    phone_offline: "スマホがネットワークにつながっていません。Wi-Fi かモバイル通信につながると自動で再接続します。",
    computer_unreachable: "パソコンが見つかりません。スマホとパソコンを同じ Wi-Fi につなぎ(社内ネットワークは端末同士を分けていることが多いので、その場合は中継サーバーを使ってください)、パソコンをスリープさせず、gtree を開いて「リモートアクセス」をオンにしてください。",
    tailscale_unreachable: "Tailscale 経由でパソコンが見つかりません。スマホの Tailscale をオンにしてパソコンと同じアカウントでログインし、パソコンをスリープさせず gtree を開いておいてください。",
    relay_unreachable: "中継サーバーにつながりません。スマホの通信が不安定か、このネットワークが中継サーバーをブロックしている可能性があります。",
    computer_offline: "パソコンが中継サーバーにつながっていません。スリープ中・オフライン・gtree が閉じている、または「リモートアクセス」で中継がオフになっている可能性があります。",
    computer_slow: "パソコンの応答が遅れています。処理中かネットワークが遅い可能性があります。再試行しています。",
    computer_up: "パソコンはオンラインですが、暗号化接続を確立できませんでした。gtree が再起動中か古い可能性があります。更新してからもう一度試してください。",
  },
  prevComputer: "前のパソコン",
  delegateHandled: "この委任はすでに処理されています",
  notWaiting: "もう待っていません",
  delegateHandledOnComputer: "この委任はパソコンですでに処理されています",
  promptChanged: "パソコンの画面が変わったため、操作しませんでした。最新の状態を確認してください",
  notInGtree: "このセッションは gtree のターミナルにありません。パソコンで対応してください",
  badKey: "接続コードが違います。読み取り直してください",
  sendFailed: "送信できませんでした。もう一度タップしてください",
  homeScreenHint: "共有 →「ホーム画面に追加」をタップすると、次からアイコンですぐ接続でき、通知も受け取れます",
  routeName: { lan: "LAN", tailscale: "Tailscale", relay: "中継" },
  via: (k) => (k === "relay" ? "中継経由で接続中" : `直接接続 · ${k === "lan" ? "LAN" : "Tailscale"}`),
  switchedTo: (k) => (k === "relay" ? "直接接続が切れたので中継に切り替えました" : `直接接続に切り替えました · ${k === "lan" ? "LAN" : "Tailscale"}`),
  whyTap: "原因",
  whyTitle: "経路ごとの状況",
  fileUnsupported: "この種類のファイルはまだスマホで開けません",
  fileForbidden: "この場所のファイルを開く権限がありません",
  fileNotFound: "パソコンにこのファイルが見つかりません",
  fileOffline: "パソコンにつながっていません。しばらくしてから試してください",
  fileFailed: "この画像を開けませんでした",
};

export const zh: Text = {
  reasons: {
    phone_offline: "手机没有网络。连上 Wi-Fi 或蜂窝网络后会自动重连。",
    computer_unreachable: "找不到电脑:手机和电脑要在同一个 Wi-Fi(公司网络常隔离设备,可改用中继),电脑别睡着,gtree 开着且「远程访问」打开。",
    tailscale_unreachable: "通过 Tailscale 找不到电脑:手机上的 Tailscale 要打开、和电脑登录同一个账号;电脑别睡着,gtree 开着。",
    relay_unreachable: "连不上中继服务器:可能手机网络不稳,或这个网络拦了中继地址。",
    computer_offline: "电脑没连上中继:电脑可能睡着了、断网了,或 gtree 没开 /「远程访问」里关掉了中继。",
    computer_slow: "电脑没及时回应,可能正忙或网络很慢,正在重试。",
    computer_up: "电脑在线,但加密连接没建起来:电脑上的 gtree 可能正在重启或版本太旧,更新后再试。",
  },
  prevComputer: "上一台电脑",
  delegateHandled: "这个委派已经处理过了",
  notWaiting: "它已经不在等你了",
  delegateHandledOnComputer: "这个委派已经在电脑上处理过了",
  promptChanged: "电脑上的画面已经变了,没有按。请看一眼最新的",
  notInGtree: "这个会话不在 gtree 的终端里,请在电脑上处理",
  badKey: "连接码不对,请重新扫码",
  sendFailed: "没发出去,请再点一次",
  homeScreenHint: "点分享 →「添加到主屏幕」,以后从图标打开就直接连上,还能收推送",
  routeName: { lan: "局域网", tailscale: "Tailscale", relay: "中继" },
  via: (k) => (k === "relay" ? "经中继连着" : `直连 · ${k === "lan" ? "局域网" : "Tailscale"}`),
  switchedTo: (k) => (k === "relay" ? "直连断了,已改走中继" : `已切到直连 · ${k === "lan" ? "局域网" : "Tailscale"}`),
  whyTap: "原因",
  whyTitle: "每条路的情况",
  fileUnsupported: "这类文件手机上还打不开",
  fileForbidden: "没有权限打开这个位置的文件",
  fileNotFound: "这个文件在电脑上找不到",
  fileOffline: "没连上电脑,稍后再试",
  fileFailed: "没能打开这张图",
};
