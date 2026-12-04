// 原型里的全部假数据。真实版本里这些来自桌面上的 gtree(经中继推过来)。
import type { PicId } from "./images";
import { tr } from "./i18n";

export type Status = "waiting" | "working" | "idle";

export interface FileChange {
  path: string;
  added: number;
  removed: number;
  /** 统一 diff 的行:" " 上下文,"+" 新增,"-" 删除,"@" 块头。 */
  diff: string[];
  /** 改的是图片:改前(新加的图没有)/ 改后。 */
  image?: { before?: PicId; after: PicId };
}

/** 委派卡片(别的 agent 经 gtree 要开标签 / 发话 / 叫停 / 让你确认)。批准由电脑上的 gtree 执行,护栏照查。 */
export interface DelegateInfo {
  kind: "open" | "send" | "interrupt" | "approve";
  /** 谁发起的「项目 / worktree」;空 = gtree 认不出 */
  from: string;
  /** 要在哪「项目 / worktree」 */
  to: string;
  /** 那头的程序(Claude Code / Codex) */
  program: string;
  /** gtree 认出了发起方(false 时卡片标琥珀、要按住才批准) */
  verified: boolean;
}

export interface Ask {
  kind: "permission" | "question" | "delegate";
  /** kind = delegate 时 */
  delegate?: DelegateInfo;
  /** 风险:删除、push、装依赖、改 CI / 部署 = high。high 的卡整张标琥珀、没有「以后这类都允许」、允许要按住。 */
  risk?: "high" | "low";
  /** high 时:一句人话写后果。 */
  consequence?: string;
  /** 它最后说的 2–3 句(让人知道为什么要做这件事)。 */
  said?: string[];
  /** 一句人话:它想干什么。 */
  title: string;
  /** 命令 / 文件 / 问题正文,等宽显示。 */
  detail?: string;
  /** 它自己给的理由(一句,终端菜单里也显示)。 */
  reason?: string;
  /** permission:按 allow / always / deny 的 id 找;high 风险的没有 always。always 的 hint 写清放行范围。 */
  options: { id: string; label: string; hint?: string; tone?: "primary" | "secondary" | "danger"; /** 真连电脑时:要按的键("1" / "2" / "esc")。 */ key?: string }[];
  /** 等了多久(分钟)。真连电脑时按 `since` 现算。 */
  minutes: number;
  /** 真连电脑时:开始等的时刻(unix 秒)。 */
  since?: number;
  /** 真连电脑时:这一问的内容签名;同一个会话问了新问题就换一张新卡。 */
  sig?: string;
  /** 真连电脑时:命令太长、开头滚出了电脑的屏幕,`detail` 只是后半截。 */
  truncated?: boolean;
  /** 真连电脑时:电脑从终端画面认出来的这块提示的指纹;按选项时带回去,电脑对得上才按。 */
  fp?: { question: string; detail: string; options: string };
}

export interface Agent {
  id: string;
  project: string;
  worktree: string;
  branch: string;
  status: Status;
  /** 一句话:在干什么 / 上次干了什么。 */
  doing: string;
  ask?: Ask;
  changes: FileChange[];
  /** 和别的 agent 的关系(在改同一个文件 / 留话)。 */
  relation?: { kind: "conflict" | "note"; text: string; conflictId?: string };
  simulator?: boolean;
  /** 真连电脑时:gtree 里内嵌终端的标签 id(没有 = 开在别的终端里,只能看状态)。 */
  tab?: string;
  /** 真连电脑时:哪个 agent(`claude` / `codex` / `antigravity`);没有 = Claude Code(老电脑、演示)。决定点进对话页还是终端页。 */
  program?: string;
}

export const PROJECTS = ["gtree", "gtravel", "shop-web"];

const relayDiff = [
  "@ 84,9 +84,14 @@ impl Relay {",
  "      pub async fn open(&self) -> Result<Conn> {",
  "          let url = self.endpoint();",
  "-         let conn = connect(&url)?;",
  "+         " + tr({ en: "// reconnect after 1s, 2s, 4s… at most every 30s", ja: "// 切断後は 1s、2s、4s… で再接続(最大 30s 間隔)", zh: "// 断线后按 1s、2s、4s… 重连,最多 30s 一次" }),
  "+         let conn = retry(|| connect(&url))",
  "+             .backoff(Duration::from_secs(1))",
  "+             .max_delay(Duration::from_secs(30))",
  "+             .await?;",
  "          self.conns.lock().push(conn.clone());",
  "-         Ok(conn)",
  "+         tracing::info!(peer = %conn.peer(), \"relay connected after {} attempts\", conn.attempts());",
  "+         Ok(conn)",
  "      }",
  "@ 131,6 +136,18 @@ impl Relay {",
  "+     " + tr({ en: "/// heartbeat: no message for 15s = disconnected; open() reconnects.", ja: "/// ハートビート:15 秒相手から何も来なければ切断とみなし、open() で再接続。", zh: "/// 心跳:15 秒没收到对方的消息就当断了,交给 open() 重连。" }),
  "+     pub fn heartbeat(&self) -> Heartbeat {",
  "+         Heartbeat::every(Duration::from_secs(15))",
  "+     }",
  "      fn endpoint(&self) -> String {",
  "          format!(\"wss://{}/v1/session/{}\", self.host, self.session)",
  "      }",
];

const loginDiff = [
  "@ 12,10 +12,22 @@ export function Login() {",
  "    const [email, setEmail] = useState(\"\");",
  "    const [password, setPassword] = useState(\"\");",
  "+   const [error, setError] = useState<string | null>(null);",
  "+   const [busy, setBusy] = useState(false);",
  "    async function submit() {",
  "-     await signIn(email, password);",
  "-     navigate(\"/trips\");",
  "+     setBusy(true);",
  "+     try {",
  "+       await signIn(email, password);",
  "+       navigate(\"/trips\");",
  "+     } catch (e) {",
  "+       setError(messageFor(e));",
  "+     } finally {",
  "+       setBusy(false);",
  "+     }",
  "    }",
];

const sessionDiffA = [
  "@ 40,7 +40,12 @@ export async function signIn(email: string, password: string) {",
  "    const res = await api.post(\"/session\", { email, password });",
  "-   if (!res.ok) throw new Error(\"login failed\");",
  "+   if (res.status === 401) throw new AuthError(\"wrong-password\");",
  "+   if (res.status === 429) throw new AuthError(\"too-many-attempts\");",
  "+   if (!res.ok) throw new AuthError(\"unknown\");",
  "    saveToken(res.body.token);",
];

const sessionDiffB = [
  "@ 38,9 +38,11 @@ export async function signIn(email: string, password: string) {",
  "-   const res = await api.post(\"/session\", { email, password });",
  "+   const res = await api.post(\"/v2/session\", { email, password, device: deviceId() });",
  "    if (!res.ok) throw new Error(\"login failed\");",
  "-   saveToken(res.body.token);",
  "+   saveToken(res.body.accessToken);",
  "+   saveRefreshToken(res.body.refreshToken);",
];

export const AGENTS: Agent[] = [
  {
    id: "relay",
    project: "gtree",
    worktree: "mobile-relay",
    branch: "feat/mobile-relay",
    status: "waiting",
    doing: tr({ en: "Adding reconnect to the relay", ja: "リレーに再接続処理を追加中", zh: "给中继加断线重连" }),
    ask: {
      kind: "permission",
      title: tr({ en: "Wants to run a command", ja: "コマンドを実行したい", zh: "要执行命令" }),
      detail: "rm -rf target && cargo build -p gtree-net",
      reason: tr({ en: "Clean old build output, then rebuild", ja: "古いビルド成果物を消してから再ビルド", zh: "清掉旧的编译产物后重新编译" }),
      risk: "high",
      consequence: tr({ en: "Deletes the whole target directory (old build output, about 3.2 GB), then rebuilds from scratch — about 4 minutes", ja: "target ディレクトリ全体(古いビルド成果物、約 3.2 GB)を削除し、最初からビルドし直します。4 分ほどかかります", zh: "会删掉整个 target 目录(旧的编译产物,约 3.2 GB),然后从头重新编译,大概要 4 分钟" }),
      said: [
        tr({ en: "Tests pass — all 22 of them.", ja: "テストは 22 件すべて通りました。", zh: "测试都过了,22 个全部通过。" }),
        tr({ en: "The old build output still has relay symbols from last time, which might get linked by mistake.", ja: "古いビルド成果物に前回の relay のシンボルが残っていて、リンク時に誤って使われるかもしれません。", zh: "旧的编译产物里还留着上次的 relay 符号,链接时可能会用错。" }),
        tr({ en: "I'd like to clear target and do a full build to make sure it compiles from a clean state.", ja: "target を消してフルビルドし、クリーンな状態でもビルドが通るか確認したいです。", zh: "我想清掉 target 再完整编一次,确认干净的状态下也能编过。" }),
      ],
      options: [
        { id: "allow", label: tr({ en: "Allow", ja: "許可", zh: "允许" }), tone: "primary" },
        { id: "deny", label: tr({ en: "Deny", ja: "拒否", zh: "拒绝" }), hint: tr({ en: "Tell it to try another way", ja: "別のやり方を考えてもらう", zh: "告诉它换个做法" }), tone: "secondary" },
      ],
      minutes: 3,
    },
    changes: [
      { path: "crates/gtree-net/src/relay.rs", added: 128, removed: 12, diff: relayDiff },
      { path: "docs/img/relay-flow.svg", added: 38, removed: 0, diff: [], image: { after: "relayFlow" } },
      { path: "crates/gtree-net/src/lib.rs", added: 4, removed: 1, diff: ["@ 3,6 +3,9 @@", "  pub mod ledger;", "+ pub mod relay;", "+ pub use relay::{Relay, Heartbeat};", "  pub mod tell;", "- pub use tell::tr;", "+ pub use tell::{tr, Note};", "+ ", "  pub fn version() -> &'static str {"] },
    ],
  },
  {
    id: "login",
    project: "gtravel",
    worktree: "login-page",
    branch: "fix/login-error",
    status: "waiting",
    doing: tr({ en: "Fixing the login page's error messages", ja: "ログイン画面のエラー表示を修正中", zh: "改登录页的报错提示" }),
    ask: {
      kind: "question",
      title: tr({ en: "It's asking you", ja: "質問があります", zh: "它在问你" }),
      detail: tr({ en: "Where should the error go when login fails?", ja: "ログイン失敗時、エラーはどこに表示しますか?", zh: "登录失败时,提示放在哪?" }),
      said: [tr({ en: "Errors are now split by type: wrong password, too many attempts, other.", ja: "エラーを種類別に分けました:パスワード違い、試行回数超過、その他。", zh: "报错提示按错误类型分开了:密码错、试太多次、其他。" }), tr({ en: "There are two common places to show them, each with trade-offs — your call.", ja: "表示位置はよくある 2 通りがあり、一長一短です。決めてください。", zh: "放的位置有两种常见做法,各有好坏,你定一下。" })],
      options: [
        { id: "1", label: tr({ en: "Red text under the input", ja: "入力欄の下に赤字で 1 行", zh: "输入框下面一行红字" }), hint: tr({ en: "Doesn't interrupt; disappears once the password is fixed", ja: "操作を妨げず、パスワードを直すと消える", zh: "不打断,改完密码就消失" }), tone: "secondary" },
        { id: "2", label: tr({ en: "Show a dialog", ja: "ダイアログを出す", zh: "弹一个提示框" }), hint: tr({ en: "More visible; needs a tap to close", ja: "目立つが、タップして閉じる必要あり", zh: "更显眼,要点一下才关" }), tone: "secondary" },
        { id: "3", label: tr({ en: "Both", ja: "両方", zh: "两个都要" }), tone: "secondary" },
      ],
      minutes: 7,
    },
    changes: [
      { path: "src/pages/Login.tsx", added: 56, removed: 20, diff: loginDiff },
      { path: "src/auth/session.ts", added: 12, removed: 3, diff: sessionDiffA },
      { path: "e2e/__screenshots__/login.png", added: 0, removed: 0, diff: [], image: { before: "loginBefore", after: "loginAfter" } },
    ],
    relation: { kind: "conflict", text: tr({ en: "Editing the same file as api-session", ja: "api-session と同じファイルを編集中", zh: "和 api-session 在改同一个文件" }), conflictId: "session" },
  },
  {
    id: "api",
    project: "gtravel",
    worktree: "api-session",
    branch: "feat/session-v2",
    status: "waiting",
    doing: tr({ en: "Switching the login API to v2", ja: "ログイン API を v2 に切り替え中", zh: "把登录接口换成 v2" }),
    ask: {
      kind: "permission",
      title: tr({ en: "Wants to edit a file", ja: "ファイルを変更したい", zh: "要修改文件" }),
      detail: "src/auth/session.ts",
      reason: tr({ en: "Switch to /v2/session and store the refresh token", ja: "/v2/session に切り替え、refresh token を保存", zh: "换成 /v2/session,并保存 refresh token" }),
      risk: "low",
      said: [tr({ en: "Login still calls the old /session endpoint.", ja: "ログインはまだ古い /session を呼んでいます。", zh: "登录现在还在调旧的 /session 接口。" }), tr({ en: "I'll switch it to /v2/session and store the refresh token so you don't have to log in again next time.", ja: "/v2/session に切り替え、ついでに refresh token を保存して次回は再ログイン不要にします。", zh: "我把它换成 /v2/session,顺便把 refresh token 存起来,下次不用重新登录。" })],
      options: [
        { id: "allow", label: tr({ en: "Allow", ja: "許可", zh: "允许" }), tone: "primary" },
        { id: "always", label: tr({ en: "Always allow this kind", ja: "今後この種類は許可", zh: "以后这类都允许" }), hint: tr({ en: "Won't ask again this session for files under src/auth/", ja: "このセッション中は src/auth/ 以下の変更を確認しない", zh: "这次会话里改 src/auth/ 下的文件不用问" }), tone: "secondary" },
        { id: "deny", label: tr({ en: "Deny", ja: "拒否", zh: "拒绝" }), tone: "secondary" },
      ],
      minutes: 1,
    },
    changes: [{ path: "src/auth/session.ts", added: 9, removed: 4, diff: sessionDiffB }],
    relation: { kind: "conflict", text: tr({ en: "Editing the same file as login-page", ja: "login-page と同じファイルを編集中", zh: "和 login-page 在改同一个文件" }), conflictId: "session" },
  },
  {
    id: "pricing",
    project: "shop-web",
    worktree: "pricing-v2",
    branch: "feat/pricing-v2",
    status: "waiting",
    doing: tr({ en: "Redoing the pricing page", ja: "料金ページを作り直し中", zh: "重做价格页" }),
    ask: {
      kind: "permission",
      title: tr({ en: "Wants to run a command", ja: "コマンドを実行したい", zh: "要执行命令" }),
      detail: "git push origin feat/pricing-v2",
      reason: tr({ en: "Push it to open a merge request", ja: "push してマージリクエストを作る", zh: "推上去开合并请求" }),
      risk: "high",
      consequence: tr({ en: "Pushes 6 commits on feat/pricing-v2 to GitHub, where everyone on the team can see them", ja: "feat/pricing-v2 の 6 個のコミットを GitHub に push します。チームの全員から見えるようになります", zh: "会把 feat/pricing-v2 上的 6 个提交推到 GitHub,团队里的人都能看到" }),
      said: [tr({ en: "The pricing page is done, and the screenshot tests are updated.", ja: "料金ページができて、スクリーンショットテストも更新しました。", zh: "价格页改完了,截图测试也更新了。" }), tr({ en: "Local tests and type checks pass.", ja: "ローカルのテストと型チェックは通っています。", zh: "本地测试和类型检查都过了。" }), tr({ en: "Pushing so I can open a merge request for review.", ja: "push してマージリクエストを作り、レビューしてもらいます。", zh: "推上去好开合并请求,让人看一下。" })],
      options: [
        { id: "allow", label: tr({ en: "Allow", ja: "許可", zh: "允许" }), tone: "primary" },
        { id: "deny", label: tr({ en: "Deny", ja: "拒否", zh: "拒绝" }), tone: "secondary" },
      ],
      minutes: 12,
    },
    changes: [
      { path: "app/pricing/page.tsx", added: 210, removed: 164, diff: ["@ 1,6 +1,8 @@", "+ import { PlanCard } from \"./plan-card\";", "+ import { plans } from \"./plans\";", "  export default function Pricing() {", "-   return <OldPricing />;", "+   return <section className=\"grid gap-6 md:grid-cols-3\">{plans.map((p) => <PlanCard key={p.id} plan={p} />)}</section>;", "  }"] },
      { path: "e2e/__screenshots__/pricing.png", added: 0, removed: 0, diff: [], image: { before: "pricingBefore", after: "pricingAfter" } },
      { path: "public/icon.png", added: 0, removed: 0, diff: [], image: { before: "iconBefore", after: "iconAfter" } },
      { path: "app/pricing/plans.ts", added: 48, removed: 0, diff: ["@ 0,0 +1,6 @@", "+ export const plans = [", `+   { id: "free", name: "${tr({ en: "Personal", ja: "個人版", zh: "个人版" })}", price: 0 },`, `+   { id: "team", name: "${tr({ en: "Team", ja: "チーム版", zh: "团队版" })}", price: null },`, "+ ];"] },
    ],
  },
  {
    id: "hunks",
    project: "gtree",
    worktree: "diff-hunks",
    branch: "feat/hunk-stage",
    status: "waiting",
    doing: tr({ en: "Adding per-hunk staging to diff", ja: "diff にハンク単位のステージを追加中", zh: "给 diff 加按块暂存" }),
    ask: {
      kind: "permission",
      title: tr({ en: "Wants to run a command", ja: "コマンドを実行したい", zh: "要执行命令" }),
      detail: "cargo build -p gtree-core",
      reason: tr({ en: "Build to check the types", ja: "ビルドして型を確認", zh: "编一下看类型对不对" }),
      risk: "low",
      said: [tr({ en: "The per-hunk staging function is written.", ja: "ハンク単位でステージする関数を書きました。", zh: "按块暂存的函数写好了。" }), tr({ en: "Building gtree-core first to check the types, then I'll write tests.", ja: "まず gtree-core をビルドして型を確認し、それからテストを書きます。", zh: "先编一下 gtree-core,看看类型对不对,再写测试。" })],
      options: [
        { id: "allow", label: tr({ en: "Allow", ja: "許可", zh: "允许" }), tone: "primary" },
        { id: "always", label: tr({ en: "Always allow this kind", ja: "今後この種類は許可", zh: "以后这类都允许" }), hint: tr({ en: "Won't ask about “cargo build” again", ja: "「cargo build」は今後確認しない", zh: "「cargo build」以后不用问" }), tone: "secondary" },
        { id: "deny", label: tr({ en: "Deny", ja: "拒否", zh: "拒绝" }), tone: "secondary" },
      ],
      minutes: 2,
    },
    changes: [{ path: "crates/gtree-core/src/hunk.rs", added: 64, removed: 8, diff: ["@ 10,4 +10,8 @@", "+ pub fn stage_hunk(repo: &Repo, hunk: &Hunk) -> Result<()> {", "+     let patch = hunk.to_patch();", "+     repo.apply(&patch, ApplyLocation::Index)", "+ }"] }],
    relation: { kind: "note", text: tr({ en: "mobile-relay left it a note: “don't touch lib.rs yet”", ja: "mobile-relay からの伝言:「lib.rs はまだ触らないで」", zh: "mobile-relay 给它留了话:「lib.rs 先别动」" }) },
  },
  {
    id: "simtest",
    project: "gtravel",
    worktree: "ios-checkout",
    branch: "feat/checkout",
    status: "working",
    doing: tr({ en: "Tapping through checkout in the iOS Simulator", ja: "iOS シミュレーターで決済フローを操作中", zh: "在 iOS 模拟器里点结账流程" }),
    simulator: true,
    changes: [{ path: "ios/Checkout/CheckoutView.swift", added: 31, removed: 6, diff: ["@ 22,3 +22,6 @@", `+     Button("${tr({ en: "Pay now", ja: "支払いを確定", zh: "确认支付" })}") { model.pay() }`, "+         .buttonStyle(.borderedProminent)", "+         .disabled(model.busy)"] }],
  },
  {
    id: "web-main",
    project: "shop-web",
    worktree: "main",
    branch: "main",
    status: "working",
    doing: tr({ en: "Drafting a blog post", ja: "ブログ記事の下書き中", zh: "在写博客文章的草稿" }),
    changes: [],
  },
  {
    id: "gtree-main",
    project: "gtree",
    worktree: "main",
    branch: "main",
    status: "idle",
    doing: tr({ en: "Idle · finished “drag file tree into terminal” 1 h ago", ja: "アイドル · 1 時間前に「ファイルツリーをターミナルへドラッグ」を完了", zh: "空闲 · 1 小时前做完「文件树拖进终端」" }),
    changes: [],
  },
  {
    id: "gtravel-main",
    project: "gtravel",
    worktree: "main",
    branch: "main",
    status: "idle",
    doing: tr({ en: "Idle · yesterday", ja: "アイドル · 昨日", zh: "空闲 · 昨天" }),
    changes: [],
  },
];

/** 演示:一张委派卡片(gtree 主线的 agent 想在 shop-web 上开 Claude Code 干活)。 */
export const DEMO_DELEGATES: Agent[] = [
  {
    id: "d:demo1",
    project: "shop-web",
    worktree: "fix-login",
    branch: "",
    status: "waiting",
    doing: "",
    changes: [],
    ask: {
      kind: "delegate",
      delegate: { kind: "open", from: "gtree / main", to: "shop-web / fix-login", program: "Claude Code", verified: true },
      title: tr({ en: "Wants to start Claude Code on shop-web / fix-login", ja: "shop-web / fix-login で Claude Code を起動して作業させたい", zh: "要在 shop-web / fix-login 开 Claude Code 干活" }),
      detail: tr({ en: "On the login page, tapping “Log in” in Safari does nothing. Check whether the form's submit event is swallowed by a passive listener, fix it, run the login case in e2e, and tell me what you found.", ja: "Safari でログイン画面の「ログイン」を押しても反応しません。form の submit イベントが passive リスナーに握りつぶされていないか調べて直し、e2e の login ケースを流して結果を教えてください。", zh: "登录页在 Safari 里点「登录」没反应:查一下 form 的 submit 事件是不是被 passive 监听吞了,修好后跑一遍 e2e 里的 login 用例,把结论告诉我。" }),
      risk: "low",
      options: [
        { id: "allow", key: "approve", label: tr({ en: "Approve & start", ja: "承認して開始", zh: "批准并开始" }), tone: "primary" },
        { id: "deny", key: "deny", label: tr({ en: "Deny", ja: "拒否", zh: "拒绝" }), hint: tr({ en: "It'll know you said no", ja: "拒否したことが相手に伝わります", zh: "它会知道你没同意" }), tone: "secondary" },
      ],
      minutes: 1,
    },
  },
];

export interface Conflict {
  id: string;
  file: string;
  a: string;
  b: string;
  /** 建议让谁先等,和一句理由。 */
  suggest: { wait: string; why: string };
  /** 两边各改了哪几行。 */
  aDiff: string[];
  bDiff: string[];
}

export const CONFLICTS: Conflict[] = [
  {
    id: "session",
    file: "src/auth/session.ts",
    a: "login",
    b: "api",
    suggest: { wait: "login", why: tr({ en: "login-page only changed 3 lines in this file, while api-session's whole task is this file. Have login-page wait and pick up after api-session finishes — fewest conflicts.", ja: "login-page はこのファイルを 3 行しか変えていませんが、api-session はこのファイルの変更そのものが作業です。login-page を待たせ、api-session が終わってから続けると衝突が最小になります。", zh: "login-page 在这个文件里只改了 3 行,api-session 整个任务就是改它。建议让 login-page 先等,对方改完它再接着改,冲突最少。" }) },
    aDiff: sessionDiffA, bDiff: sessionDiffB },
];

/** 终端里的一段:文字 + 颜色角色。path 段在「精简」模式下可点。 */
export interface Span {
  t: string;
  c?: "fg" | "dim" | "ai" | "warn" | "danger" | "ok" | "user";
  path?: string;
  bold?: boolean;
}

export type TermBlock =
  | { kind: "line"; spans: Span[] }
  | { kind: "fold"; id: string; title: string; lines: Span[][] }
  | { kind: "menu"; title: string; detail: string; reason: string; options: string[] };

const L = (...spans: Span[]): TermBlock => ({ kind: "line", spans });

const testOutput: Span[][] = [
  [{ t: "   Compiling gtree-core v0.4.2", c: "ok" }],
  [{ t: "   Compiling gtree-net v0.4.2", c: "ok" }],
  [{ t: "    Finished test [unoptimized] in 41.2s", c: "ok" }],
  [{ t: "     Running unittests src/lib.rs", c: "dim" }],
  ...Array.from({ length: 22 }, (_, i): Span[] => [
    { t: `test relay::tests::${["reconnect_backoff", "heartbeat_timeout", "drop_peer", "resume_session", "ordering", "auth_refresh"][i % 6]}_${i} ... `, c: "dim" },
    { t: "ok", c: "ok" },
  ]),
  [{ t: "test result: ok. 22 passed; 0 failed", c: "ok" }],
];

/** mobile-relay 的一屏 Claude Code(约 45 列)。 */
export const TERMINAL: TermBlock[] = [
  L({ t: "╭───────────────────────────────────────╮", c: "dim" }),
  L({ t: "│ ", c: "dim" }, { t: "✻ ", c: "ai" }, { t: "Claude Code", bold: true }, { t: "                         │", c: "dim" }),
  L({ t: "│   ", c: "dim" }, { t: "~/gtree/.worktrees/mobile-relay", c: "dim" }, { t: "     │", c: "dim" }),
  L({ t: "╰───────────────────────────────────────╯", c: "dim" }),
  L({ t: "" }),
  L({ t: "> ", c: "user" }, { t: tr({ en: "Add reconnect to relay, then do a full build", ja: "relay に再接続を入れて、フルビルドして", zh: "给 relay 加上断线重连,然后完整编一次" }), c: "user" }),
  L({ t: "" }),
  L({ t: "● ", c: "ai" }, { t: tr({ en: "First, let's see how the connection is set up now.", ja: "まず今の接続の作り方を見ます。", zh: "先看现在的连接是怎么建的。" }) }),
  L({ t: "" }),
  L({ t: "● ", c: "ok" }, { t: "Read", bold: true }, { t: "(" }, { t: "crates/gtree-net/src/relay.rs", path: "crates/gtree-net/src/relay.rs" }, { t: ")" }),
  L({ t: "  ⎿  Read 214 lines", c: "dim" }),
  L({ t: "" }),
  L({ t: "● ", c: "ok" }, { t: "Update", bold: true }, { t: "(" }, { t: "crates/gtree-net/src/relay.rs", path: "crates/gtree-net/src/relay.rs" }, { t: ")" }),
  L({ t: "  ⎿  Updated with ", c: "dim" }, { t: "128", c: "ok" }, { t: " additions and ", c: "dim" }, { t: "12", c: "danger" }, { t: " removals", c: "dim" }),
  L({ t: "     87       let url = self.endpoint();", c: "dim" }),
  L({ t: "     88  -    let conn = connect(&url)?;", c: "danger" }),
  L({ t: "     88  +    let conn = retry(|| connect(&url))", c: "ok" }),
  L({ t: "     89  +        .backoff(Duration::from_secs(1))", c: "ok" }),
  L({ t: "" }),
  L({ t: "● ", c: "ok" }, { t: "Update", bold: true }, { t: "(" }, { t: "crates/gtree-net/src/lib.rs", path: "crates/gtree-net/src/lib.rs" }, { t: ")" }),
  L({ t: "  ⎿  Updated with ", c: "dim" }, { t: "4", c: "ok" }, { t: " additions and ", c: "dim" }, { t: "1", c: "danger" }, { t: " removal", c: "dim" }),
  L({ t: "" }),
  L({ t: "● ", c: "ok" }, { t: "Bash", bold: true }, { t: "(cargo test -p gtree-net)" }),
  { kind: "fold", id: "test", title: tr({ en: "cargo test output", ja: "cargo test の出力", zh: "cargo test 的输出" }), lines: testOutput },
  L({ t: "" }),
  L({ t: "● ", c: "ai" }, { t: tr({ en: "Tests pass. The old build has stale relay symbols,", ja: "テストは通りました。古い成果物に前回の relay シンボルがあるので、", zh: "测试都过了。旧产物里有上次的 relay 符号," }) }),
  L({ t: tr({ en: "  so I'd like to clean and do a full build.", ja: "  消してフルビルドし直したいです。", zh: "  我想清掉再完整编一次。" }) }),
  L({ t: "" }),
  {
    kind: "menu",
    title: "Bash command",
    detail: "rm -rf target && cargo build -p gtree-net",
    reason: tr({ en: "Clean old build output, then rebuild", ja: "古いビルド成果物を消してから再ビルド", zh: "清掉旧的编译产物后重新编译" }),
    options: ["Yes", "Yes, and don't ask again for rm commands", "No, and tell Claude what to do differently"],
  },
];
