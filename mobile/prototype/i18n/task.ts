// 手机上新开任务(B19 第 5 步 / mobile.md 1b):「新任务」面板、选在哪做、开工后的提示。
// 加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
export interface Text {
  title: string;
  /** 「全部」页头那颗胶囊上的字 */
  btn: string;
  /** 「等你」页头 ＋ 的读屏文字 */
  plusLabel: string;
  placeholder: string;
  where: string;
  use: string;
  start: string;
  starting: string;
  search: string;
  recent: string;
  /** 「2 小时前有动静」 */
  activeAgo: (ago: string) => string;
  working: string;
  waiting: string;
  /** 选了有 agent 在干活的线 */
  busyWarn: string;
  offline: string;
  noReply: string;
  gone: string;
  disabled: string;
  noAgent: (name: string) => string;
  noProjects: string;
  noMatch: string;
  failed: (msg: string) => string;
  gotIt: string;
  /** 对话页:刚开的会话还没起来 */
  startingAgent: (name: string) => string;
  notUpYet: string;
  /** 主工作区(项目本身那条线)的标注 */
  mainLine: string;
}

export const en: Text = {
  title: "New task",
  btn: "New task",
  plusLabel: "Start a new task",
  placeholder: "What should it do?\ne.g. Fix the error on the login page",
  where: "Where",
  use: "Use",
  start: "Start",
  starting: "Starting…",
  search: "Search projects, names or branches",
  recent: "Recent",
  activeAgo: (ago) => `Active ${ago}`,
  working: "Working",
  waiting: "Waiting for you",
  busyWarn: "Something's already working here — they may edit the same files",
  offline: "Your computer isn't connected. You can start once it's back.",
  noReply: "No response from your computer. Try again.",
  gone: "That one's gone from your computer. Pick another.",
  disabled: "Your computer doesn't allow this phone to start tasks. On the computer, open Settings › Remote control and turn on \"Can start new tasks from this phone\" under this phone.",
  noAgent: (name) => `${name} isn't installed on your computer`,
  noProjects: "gtree on your computer has no projects open yet",
  noMatch: "Nothing matches",
  failed: (msg) => `Couldn't start: ${msg}`,
  gotIt: "Got it",
  startingAgent: (name) => `Starting ${name}…`,
  notUpYet: "Not up yet — check the terminal",
  mainLine: "main folder",
};

export const ja: Text = {
  title: "新しいタスク",
  btn: "新しいタスク",
  plusLabel: "新しいタスクを開始",
  placeholder: "何をしてもらう?\n例:ログイン画面のエラーを直して",
  where: "場所",
  use: "使う",
  start: "開始",
  starting: "開始しています…",
  search: "プロジェクト・名前・ブランチで検索",
  recent: "最近",
  activeAgo: (ago) => `${ago}に動きあり`,
  working: "作業中",
  waiting: "あなた待ち",
  busyWarn: "ここではすでに作業中です。同じファイルを変更するかもしれません",
  offline: "パソコンにつながっていません。つながったら開始できます",
  noReply: "パソコンから応答がありません。もう一度試してください",
  gone: "パソコン上にもうありません。別の場所を選んでください",
  disabled: "パソコンでこのスマホからのタスク開始が許可されていません。パソコンの「設定 › リモート操作」で、このスマホの「このスマホから新しいタスクを開始できる」をオンにしてください",
  noAgent: (name) => `パソコンに ${name} がありません`,
  noProjects: "パソコンの gtree でまだプロジェクトが開かれていません",
  noMatch: "見つかりません",
  failed: (msg) => `開始できませんでした:${msg}`,
  gotIt: "OK",
  startingAgent: (name) => `${name} を起動しています…`,
  notUpYet: "まだ起動していません。ターミナルを見る",
  mainLine: "メイン",
};

export const zh: Text = {
  title: "新任务",
  btn: "新任务",
  plusLabel: "新开任务",
  placeholder: "让它做什么?\n例如:把登录页的报错修掉",
  where: "在哪做",
  use: "用",
  start: "开工",
  starting: "正在开…",
  search: "搜项目、名字或分支",
  recent: "最近",
  activeAgo: (ago) => `${ago}有动静`,
  working: "在干活",
  waiting: "在等你",
  busyWarn: "这里已经有一个在干活,两个可能改到同一批文件",
  offline: "电脑没连上,连上后才能开工",
  noReply: "电脑没回应,再试一次",
  gone: "这条线在电脑上已经不在了,换一个吧",
  disabled: "电脑上没允许这台手机新开任务。在电脑的「设置 › 远程控制」里,打开这台手机下面的「能从这台手机新开任务」",
  noAgent: (name) => `电脑上没找到 ${name}`,
  noProjects: "电脑上的 gtree 还没打开项目",
  noMatch: "没有找到",
  failed: (msg) => `没开成:${msg}`,
  gotIt: "知道了",
  startingAgent: (name) => `${name} 正在启动…`,
  notUpYet: "还没起来,去终端看看",
  mainLine: "主目录",
};
