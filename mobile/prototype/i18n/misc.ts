// 其余页面的文字:语音派活、模拟器、在改同一个文件、改动 / diff、看图器、改前改后对比。
// 加字段时 en / ja / zh 三份一起写(漏一种 tsc 报错)。
export interface Text {
  // 语音派活
  voiceTitle: string;
  voiceDesc: string;
  voiceSaid: string;
  voiceExample: string;
  voiceTask: string;
  voiceFinding: string;
  voiceMic: string;
  voiceListening: string;
  voiceHeard: string;
  voiceTapToSpeak: string;
  voiceProject: string;
  voiceTodo: string;
  voiceWhere: string;
  voiceWhereK: string;
  voiceWhereV: (wt: string) => string;
  voiceWhereSub: (wt: string) => string;
  voiceFromK: string;
  voiceFromV: string;
  voiceStarted: string;
  voiceOk: string;
  voiceOpen: string;

  // 模拟器
  simTitle: string;
  simUsing: (wt: string) => string;
  simLog1: string;
  simLog2: string;
  simYouTapped: string;
  simHandBack: string;
  simTakeOver: string;
  simPause: string;
  simPaused: string;
  simCheckoutTitle: string;
  simTrip: string;
  simDates: string;
  simRoom: string;
  simCoupon: string;
  simTotal: string;
  simPay: string;

  // 在改同一个文件
  conflictTitle: string;
  conflictWait: (wt: string) => string;
  conflictWaitHint: (other: string, file: string) => string;
  conflictLetBe: string;
  conflictLetBeHint: string;
  conflictBoth: string;
  conflictEditing: string;
  conflictWhy: string;
  conflictWhat: string;
  conflictSuggested: string;
  conflictNoteSent: (wt: string) => string;
  conflictNoteDesc: (file: string) => string;

  // 改动
  changesTitle: string;
  changesSub: (wt: string, n: number, add: number, del: number) => string;
  changesImgChanged: string;
  changesImgNew: string;
  changesNone: string;
  diffNear: (line: number) => string;
  diffReadOnly: string;
  diffNoChange: string;

  // 看图器 / 对比
  viewImage: (name: string) => string;
  share: string;
  checkerOff: string;
  checkerOn: string;
  loadingFull: string;
  transparent: string;
  from: (who: string) => string;
  savedToPhotos: string;
  shareOpened: string;
  imageCopied: string;
  pathCopied: string;
  openedOn: (computer: string, name: string) => string;
  actSave: string;
  actShare: string;
  actCopy: string;
  actPath: string;
  actDesktop: string;
  actDesktopHint: (computer: string) => string;
  modeSlider: string;
  modeOverlay: string;
  modeSide: string;
  before: string;
  after: string;
  beforeAfter: string;
  sizeSame: string;
  sizeChanged: string;
}

export const en: Text = {
  voiceTitle: "Say it, hand it off",
  voiceDesc: "Say which project and what to do; gtree finds a free spot and an agent gets started.",
  voiceSaid: "Go to gtravel and fix the login page",
  voiceExample: "e.g. go to gtravel and fix the login page",
  voiceTask: "Fix the login page",
  voiceFinding: "Finding a good spot…",
  voiceMic: "Start speaking",
  voiceListening: "Listening…",
  voiceHeard: "Got it",
  voiceTapToSpeak: "Tap to speak",
  voiceProject: "Project",
  voiceTodo: "Task",
  voiceWhere: "Where & starting point",
  voiceWhereK: "Where",
  voiceWhereV: (wt) => `A new copy: ${wt}`,
  voiceWhereSub: (wt) => `${wt} is waiting for your answer, left it alone`,
  voiceFromK: "From",
  voiceFromV: "Latest code on main",
  voiceStarted: "Started — the agent is reading the login page",
  voiceOk: "OK",
  voiceOpen: "Take a look",

  simTitle: "Simulator",
  simUsing: (wt) => `In use by ${wt}'s agent`,
  simLog1: "Agent tapped “Checkout”",
  simLog2: "Agent entered coupon TRIP20",
  simYouTapped: "You tapped the screen",
  simHandBack: "Hand back",
  simTakeOver: "Let me tap",
  simPause: "Pause it",
  simPaused: "Asked the agent to stop using the simulator",
  simCheckoutTitle: "Confirm order",
  simTrip: "Kyoto · 3 nights",
  simDates: "Nov 21 – Nov 24 · 2 adults",
  simRoom: "Room",
  simCoupon: "Coupon TRIP20",
  simTotal: "Total",
  simPay: "Pay now",

  conflictTitle: "Same file, two agents",
  conflictWait: (wt) => `${wt} waits`,
  conflictWaitHint: (other, file) => `Resume after ${other} is done with ${file}`,
  conflictLetBe: "Let them be",
  conflictLetBeHint: "Both keep going; you resolve conflicts when merging",
  conflictBoth: " and ",
  conflictEditing: " are both editing ",
  conflictWhy: ", in the same function. If both commit, merging will conflict.",
  conflictWhat: "What to do",
  conflictSuggested: "Suggested",
  conflictNoteSent: (wt) => `Left a note for ${wt}`,
  conflictNoteDesc: (file) => `It will pause after its current task and resume once the other side is done with ${file}. No need to watch — you'll be told.`,

  changesTitle: "Changes",
  changesSub: (wt, n, add, del) => `${wt} · ${n} ${n === 1 ? "file" : "files"} · +${add} −${del}`,
  changesImgChanged: "Image changed · tap to compare",
  changesImgNew: "New image",
  changesNone: "No changes yet.",
  diffNear: (line) => `Near line ${line}`,
  diffReadOnly: "Read-only · vs. before it started",
  diffNoChange: "It read this file in the terminal; no changes yet.",

  viewImage: (name) => `View ${name}`,
  share: "Share",
  checkerOff: "Hide checkerboard",
  checkerOn: "Show checkerboard",
  loadingFull: "Loading original…",
  transparent: " · transparent",
  from: (who) => `From ${who}`,
  savedToPhotos: "Saved to Photos",
  shareOpened: "Opened share sheet",
  imageCopied: "Image copied",
  pathCopied: "Path copied",
  openedOn: (computer, name) => `Opened ${name} on ${computer}`,
  actSave: "Save to Photos",
  actShare: "Share…",
  actCopy: "Copy image",
  actPath: "Copy path",
  actDesktop: "Open on computer",
  actDesktopHint: (computer) => `Opens with the default app on ${computer}`,
  modeSlider: "Slider",
  modeOverlay: "Overlay",
  modeSide: "Side by side",
  before: "Before",
  after: "After",
  beforeAfter: "Before → After",
  sizeSame: "Same size",
  sizeChanged: "Size changed: ",
};

export const ja: Text = {
  voiceTitle: "話して、作業を頼む",
  voiceDesc: "どのプロジェクトで何をするかを話すと、gtree が空いている場所を見つけて agent が作業を始めます。",
  voiceSaid: "gtravel のログイン画面を直して",
  voiceExample: "例:gtravel のログイン画面を直して",
  voiceTask: "ログイン画面を直す",
  voiceFinding: "作業場所を探しています…",
  voiceMic: "話し始める",
  voiceListening: "聞いています…",
  voiceHeard: "聞き取りました",
  voiceTapToSpeak: "タップして話す",
  voiceProject: "プロジェクト",
  voiceTodo: "やること",
  voiceWhere: "作業場所と開始地点",
  voiceWhereK: "場所",
  voiceWhereV: (wt) => `新しく ${wt} を作成`,
  voiceWhereSub: (wt) => `${wt} は回答待ちのため、そのままにしました`,
  voiceFromK: "開始地点",
  voiceFromV: "main の最新コード",
  voiceStarted: "開始しました。agent がログイン画面を読んでいます",
  voiceOk: "OK",
  voiceOpen: "見に行く",

  simTitle: "シミュレーター",
  simUsing: (wt) => `${wt} の agent が使用中`,
  simLog1: "agent が「購入手続きへ」をタップ",
  simLog2: "agent がクーポン TRIP20 を入力",
  simYouTapped: "画面をタップしました",
  simHandBack: "agent に返す",
  simTakeOver: "自分で操作",
  simPause: "一時停止させる",
  simPaused: "シミュレーターの操作を一時停止させました",
  simCheckoutTitle: "注文の確認",
  simTrip: "京都 · 3 泊",
  simDates: "11月21日〜11月24日 · 大人 2 名",
  simRoom: "宿泊料",
  simCoupon: "クーポン TRIP20",
  simTotal: "合計",
  simPay: "支払う",

  conflictTitle: "同じファイルを編集中",
  conflictWait: (wt) => `${wt} を待たせる`,
  conflictWaitHint: (other, file) => `${other} が ${file} を直し終えてから再開`,
  conflictLetBe: "そのままにする",
  conflictLetBeHint: "両方とも続行。マージ時に自分でコンフリクトを解消します",
  conflictBoth: " と ",
  conflictEditing: " が両方とも ",
  conflictWhy: " の同じ関数を編集しています。両方がコミットするとマージでコンフリクトします。",
  conflictWhat: "どうする?",
  conflictSuggested: "おすすめ",
  conflictNoteSent: (wt) => `${wt} に伝えました`,
  conflictNoteDesc: (file) => `今の作業が終わったら一旦止まり、もう一方が ${file} を直し終えてから再開します。見張る必要はありません。終わったらお知らせします。`,

  changesTitle: "変更",
  changesSub: (wt, n, add, del) => `${wt} · ${n} ファイル · +${add} −${del}`,
  changesImgChanged: "画像を変更 · タップで変更前後を比較",
  changesImgNew: "新しい画像",
  changesNone: "まだ変更はありません。",
  diffNear: (line) => `${line} 行目付近`,
  diffReadOnly: "読み取り専用 · 作業開始前との比較",
  diffNoChange: "ターミナルでこのファイルを読みましたが、まだ変更はありません。",

  viewImage: (name) => `${name} を表示`,
  share: "共有",
  checkerOff: "市松模様を消す",
  checkerOn: "市松模様を表示",
  loadingFull: "元画像を取得中…",
  transparent: " · 透過",
  from: (who) => `${who} から`,
  savedToPhotos: "写真に保存しました",
  shareOpened: "共有シートを開きました",
  imageCopied: "画像をコピーしました",
  pathCopied: "パスをコピーしました",
  openedOn: (computer, name) => `${computer} で ${name} を開きました`,
  actSave: "写真に保存",
  actShare: "共有…",
  actCopy: "画像をコピー",
  actPath: "パスをコピー",
  actDesktop: "パソコンで開く",
  actDesktopHint: (computer) => `${computer} の既定のアプリで開きます`,
  modeSlider: "スライダー",
  modeOverlay: "重ねる",
  modeSide: "並べる",
  before: "変更前",
  after: "変更後",
  beforeAfter: "変更前 → 変更後",
  sizeSame: "サイズ変更なし",
  sizeChanged: "サイズ変更:",
};

export const zh: Text = {
  voiceTitle: "说一句,派个活",
  voiceDesc: "说清楚去哪个项目、干什么;gtree 会找个空着的地方让 agent 开工。",
  voiceSaid: "去 gtravel 修一下登录页",
  voiceExample: "例如:去 gtravel 修一下登录页",
  voiceTask: "修一下登录页",
  voiceFinding: "在找合适的地方…",
  voiceMic: "开始说话",
  voiceListening: "在听…",
  voiceHeard: "听完了",
  voiceTapToSpeak: "点一下开始说",
  voiceProject: "项目",
  voiceTodo: "要做的",
  voiceWhere: "在哪做、从哪开始",
  voiceWhereK: "在哪做",
  voiceWhereV: (wt) => `另开一份新的 ${wt}`,
  voiceWhereSub: (wt) => `原来的 ${wt} 正在等你回答,没动它`,
  voiceFromK: "从哪开始",
  voiceFromV: "main 上最新的代码",
  voiceStarted: "已开工,agent 开始读登录页了",
  voiceOk: "好的",
  voiceOpen: "去看看",

  simTitle: "模拟器",
  simUsing: (wt) => `${wt} 的 agent 正在用`,
  simLog1: "agent 点了「去结账」",
  simLog2: "agent 输入了优惠码 TRIP20",
  simYouTapped: "你点了一下画面",
  simHandBack: "交还给 agent",
  simTakeOver: "我来点",
  simPause: "让它停一下",
  simPaused: "已让 agent 暂停操作模拟器",
  simCheckoutTitle: "确认订单",
  simTrip: "京都 · 3 晚",
  simDates: "11 月 21 日 — 11 月 24 日 · 2 位成人",
  simRoom: "房费",
  simCoupon: "优惠码 TRIP20",
  simTotal: "合计",
  simPay: "确认支付",

  conflictTitle: "在改同一个文件",
  conflictWait: (wt) => `让 ${wt} 先等`,
  conflictWaitHint: (other, file) => `等 ${other} 改完 ${file} 再接着做`,
  conflictLetBe: "随它们去",
  conflictLetBeHint: "两边都接着改,合并时你自己解决冲突",
  conflictBoth: " 和 ",
  conflictEditing: " 都在改 ",
  conflictWhy: ",而且改的是同一个函数。两边都提交的话,合并时会冲突。",
  conflictWhat: "怎么办",
  conflictSuggested: "建议",
  conflictNoteSent: (wt) => `已给 ${wt} 留话`,
  conflictNoteDesc: (file) => `它这次的事做完会先停下,等另一边改完 ${file} 再接着做。不用盯着,好了会告诉你。`,

  changesTitle: "改动",
  changesSub: (wt, n, add, del) => `${wt} · ${n} 个文件 · +${add} −${del}`,
  changesImgChanged: "改了这张图 · 点开对比改前改后",
  changesImgNew: "新加的图",
  changesNone: "它还没有改动。",
  diffNear: (line) => `第 ${line} 行附近`,
  diffReadOnly: "只读 · 和它开工前比",
  diffNoChange: "它在终端里读了这个文件,还没改动。",

  viewImage: (name) => `看图 ${name}`,
  share: "分享",
  checkerOff: "关掉棋盘格",
  checkerOn: "显示棋盘格",
  loadingFull: "正在取原图…",
  transparent: " · 透明底",
  from: (who) => `来自 ${who}`,
  savedToPhotos: "已存到相册",
  shareOpened: "已打开系统分享",
  imageCopied: "图片已复制",
  pathCopied: "路径已复制",
  openedOn: (computer, name) => `已在 ${computer} 上打开 ${name}`,
  actSave: "存到相册",
  actShare: "分享…",
  actCopy: "复制图片",
  actPath: "复制路径",
  actDesktop: "在电脑上打开",
  actDesktopHint: (computer) => `用 ${computer} 上的默认程序打开`,
  modeSlider: "滑杆",
  modeOverlay: "叠加",
  modeSide: "并排",
  before: "改前",
  after: "改后",
  beforeAfter: "改前 → 改后",
  sizeSame: "尺寸没变",
  sizeChanged: "尺寸变了:",
};
