# 架构与数据流

> CLAUDE.md 给规则,本文给「为什么这么分层、数据怎么流」。

## 目录结构

```
gtree/
├── CLAUDE.md                 ← AI/人必读:规则、约定、踩坑、文档索引
├── docs/                     ← 详细文档(本目录)
├── integrations/claude-code/ ← Claude Code 集成(hook + prompt + 安装说明)
├── Cargo.toml                ← workspace root
└── crates/
    ├── gtree-core/           ← 纯 Git 逻辑层,零 UI / 零 AI 依赖
    │   └── src/
    │       ├── lib.rs        ← 公共 API 导出
    │       ├── repo.rs       ← Repository 句柄(打开/验证)
    │       ├── worktree.rs   ← worktree 枚举、ahead/behind、未提交计数
    │       ├── branch.rs     ← 分支列表(按 tip 时间排序、本地优先)
    │       ├── graph.rs      ← commit DAG 构建 + 泳道布局(layout)
    │       ├── diff.rs       ← 跨 rev tree-to-tree diff(imara 行级 hunk);未提交改动按已暂存 / 未暂存两边算
    │       ├── hunk.rs       ← 按块暂存 / 取消暂存 / 撤销:单块补丁 + `git apply`(有单元测试)
    │       ├── git_ops.rs    ← 写操作 shell 调系统 git(push/pull/reset/...)
    │       ├── snapshot.rs   ← 工作区快照(记录/对比/回滚)
    │       ├── agent.rs      ← AI agent 会话状态(hook 事件 → 阶段/detail)
    │       ├── transcript.rs ← 会话记录(jsonl)的内容块 → 对话条目 → 终端文本(回放用)
    │       ├── claude_sessions.rs ← Claude Code 历史会话(jsonl)索引:按 cwd 归属到仓库
    │       ├── filetree.rs   ← worktree 文件树(git 视角:ls-files 已跟踪 / 未跟踪 / 被忽略)
    │       ├── fs_ops.rs     ← 文件树里的写操作:新建文件 / 文件夹、重命名(移动)、永久删除、名字检查(有单元测试)
    │       ├── overlap.rs    ← 跨 worktree 文件重叠检测
    │       ├── search.rs     ← 跨文件内容搜索(`git grep`,Cmd+Shift+F)
    │       ├── symbols.rs    ← 跳到定义的符号索引(tree-sitter 按名字,不接 LSP)
    │       └── ai_meta.rs    ← 从 diff 提取 AI 友好元数据(规划中)
    │
    ├── gtree-ai/             ← AI 集成层(可选、可替换,尚未接入)
    │
    ├── gtree-sim/            ← 内置的 iOS 模拟器(只认模拟器,不依赖 git / gpui)
    │   └── src/
    │       ├── simctl.rs     ← 建 / 开 / 关 / 删设备、装 App、启动 App(xcrun simctl --set ~/.gtree/sim/devices)
    │       ├── registry.rs   ← ~/.gtree/sim/<udid>.json:哪些设备归 gtree、界面该显示哪台;早期设备的迁移
    │       ├── build.rs      ← 找工程 / scheme、xcodebuild 编模拟器版、认是不是模拟器版、装进去并启动
    │       ├── display.rs    ← 读设备主屏的 IOSurface(截图、实时画面)
    │       ├── hid.rs        ← 发触摸 / 按键 / 按钮(SimulatorKit 的 Indigo HID)
    │       └── objc.rs       ← 直接调 objc_msgSend 的小工具(XPC 代理不能走 msg_send!)
    │
    ├── gtree-net/            ← agent 协作网络(跨项目;设计见 agent-network.md)
    │   └── src/
    │       ├── ledger.rs     ← 跨项目账本:~/.gtree/gtree.db(SQLite,WAL,多进程写)
    │       ├── deps.rs       ← 项目依赖自动识别(Cargo / npm / go.mod)
    │       ├── look.rs       ← 「看」:汇总所有项目上的 agent 与 worktree;新会话的上下文注入
    │       ├── ask.rs        ← 「问」:对方会话的分身回答(claude -p --resume --fork-session)
    │       └── mcp.rs        ← `gtree mcp`:给 agent 的 MCP 服务(stdio JSON-RPC)
    │
    ├── gpui-term/            ← 可嵌入 GPUI 的极简终端(独立包,不依赖 gtree;见下文,
    │                            内部结构见它的 README)
    │
    └── gtree-ui/             ← GPUI 应用层
        └── src/
            ├── main.rs       ← 入口 + 子命令(snapshot / agent-event / install-claude / uninstall-claude /
            │                    worktrees / claude-sessions / mcp / deps / session-context)
            ├── claude_integration.rs ← Claude Code 集成的安装 / 卸载 / 状态(CLI 与设置面板共用,见下文)
            ├── hook_kit.rs   ← 装进别家 agent 的 hook 脚本 / 命令生成器 + fail-open 约定(三家共用,见「Agent 集成的安装」)
            ├── app.rs        ← 窗口创建、全局键绑定;启动参数 --tab / --select / --snapshot
            ├── recent.rs     ← 最近 workspace 持久化(~/.gtree/recent.json)
            ├── open_request.rs ← `gtree <路径>` 的解析、单实例通道(Unix socket)、冷启动拉起界面
            ├── cli_install.rs  ← 「gtree 命令」:默认安装(安装脚本 / 首次启动)、PATH 里可写目录的软链或 shell 配置里的一行
            ├── fuzzy.rs      ← Cmd+P 的模糊匹配与打分
            ├── syntax.rs     ← 文件查看按扩展名认语言(交给代码编辑器高亮)
            ├── updater.rs    ← 正式版自动更新:拉清单 → 下载校验 → 原地换 .app → 重启(系统 curl/ditto)
            ├── prefs.rs      ← 应用偏好 ~/.gtree/settings.json(language、onboarding、claude_integration)
            ├── capture.rs    ← 截 gtree 自己的窗口(--snapshot 存 PNG / 引导背板取缩小像素),免权限
            ├── plugins/      ← 插件(设置里能开关的功能):Markdown 预览、PDF 预览(pdf.rs:CoreGraphics 画页),见下文「插件」
            ├── i18n/         ← 界面多语言(en / ja / zh):每个界面区域一个文件,见下文「界面多语言」
            ├── state/        ← Entity 层(GPUI 状态模型)
            │   ├── workspace.rs ← 主状态:repo、worktrees、graph、快照、自动拉取、监听
            │   ├── history.rs   ← AI tab 的历史会话索引、搜索、回放
            │   ├── network.rs   ← 协作视图:所有项目 / worktree / agent、依赖、往来(两步加载)
            │   ├── diff.rs      ← Diff 对比状态
            │   └── graph.rs     ← (占位,graph 数据在 workspace 里)
            └── views/        ← View 层(GPUI 渲染),按视图一文件一块
                ├── root.rs      ← 骨架:RootView 定义、仓库开关、欢迎页、
                │                   git 操作弹窗、Render 分派
                ├── chrome.rs    ← 窗口外框:透明标题栏的拖动区、侧栏 / 后退 / 前进、主区工具条
                ├── common.rs    ← 各视图共用的小组件(licon / agent 状态图标 / …)
                ├── overview.rs  ← 工作台:worktree 单行列表(按紧急度分组)/ 改动面板 / 同改文件清单
                ├── tokens.rs    ← 语义色(需要你 / 有风险 / AI 在干活 / 已暂存),深浅各一套
                ├── graph_view.rs← Graph:泳道图绘制 / Stash 抽屉 / commit 详情抽屉
                ├── diff_view.rs ← Diff:对比端选择 / 文件列表 / 行级内容(含拖选)
                ├── snapshot.rs  ← 时间线(agent 每一轮)+ 旧版快照入口
                ├── file.rs      ← 文件面板 + 查看 / 编辑(gpui-component 代码编辑器)
                ├── code_nav.rs  ← 文件页跳到定义:编辑器的定义提供者、跨文件跳转、同名选择框、索引后台刷新
                ├── find.rs      ← 跨文件搜索浮层(Cmd+Shift+F)
                ├── quick_open.rs← 快速跳转文件(Cmd+P)+ 命令面板(Cmd+Shift+P,同一个浮层)
                ├── chat.rs      ← AI Tab:左栏历史 / 搜索,回放头部与查找栏
                ├── ai_terminal.rs ← AI Tab:每 worktree 一个内嵌终端跑 claude
                ├── panes.rs     ← 主区域分屏:最多 4 块、每块一排标签、拖放落点、分隔条、焦点、布局持久化;panes/layout.rs 是纯数据的布局模型(有单元测试)
                ├── open_paths.rs ← 打开外面给的路径(`gtree <路径>` / Finder / 终端 ⌘ 点):找项目和线、切过去、打开到行
                ├── file_window.rs ← 「在新窗口打开」:单文件窗口(自己一份编辑器,内容和主窗口共享,回到前台重读)
                ├── file_tab.rs  ← 文件标签的视图状态(每个标签一份编辑器)+ 和共享内容同步、收掉没用的
                ├── file_ops.rs  ← 文件树的就地新建 / 重命名(行内输入框)、删除确认、拖动移动;改名 / 删除后同步打开着的标签
                ├── git_gutter.rs ← 编辑器行号旁的 git 改动标记(外层 canvas 画)、⌥F5 跳转、点标记看旧内容 / 撤销这一块
                ├── sidebar.rs   ← 侧栏:视图导航 + 项目(仓库 → worktree,带 claude 状态)
                ├── network.rs   ← 协作:跨项目关系图(canvas 画连线)+ 往来列表 + 任意 worktree 开工
                ├── status_bar.rs← 底部状态栏
                ├── onboarding.rs← 首次启动引导:Global 状态、首启判定、阻尼动画、卡片渲染、键盘
                ├── clip_player.rs← 引导动图播放器(独立 Entity,逐帧流式解动画 WebP)
                └── backdrop.rs  ← 引导背板:截图能不能用的判定 + 缩小模糊
```

> 各视图以 `impl RootView` 的形式分散在这些文件里(同 crate 内合法),共享 `RootView`
> 的字段 —— 故字段是 `pub(crate)` 而非 module 私有。这样拆的代价最小:不用把状态
> 拆成多个 Entity,也不用给每个视图设计参数结构体;换来的是**改某个视图时不必在
> 几千行里找位置**。`views/chat.rs` 是个例外,它不碰 `RootView` 私有字段,
> 而是接一个 `ChatRender` 参数结构体 —— 新视图建议照它写。

## 模块职责边界(最重要的设计原则)

```
gtree-core        ← 只知道 git,不知道 UI,不知道 AI
    ↓ 返回 Rust 类型(无序列化)
gtree-ai          ← 只知道 AI API,接收 gtree-core 的元数据结构体
    ↓ 返回标注字符串
gtree-net         ← 跨项目:账本、依赖、看 / 问、MCP。依赖 gtree-core 和 gtree-sim(模拟器工具);
    ↓              子命令(mcp / deps / session-context)和 state/network.rs 用它
gtree-sim         ← 只认 iOS 模拟器(Xcode 的私有框架 + simctl),gtree-net 的 sim_* 工具和右面板「模拟器」都用它
gtree-ui (state/) ← 持有 core + ai 的输出,驱动 UI 更新
    ↓ cx.notify()
gtree-ui (views/) ← 只做渲染,不做业务逻辑
```

**严格规则**:`views/` 中的代码不直接调用 gitoxide,必须通过 `state/` 的 Entity。

## GPUI Entity 模型

GPUI 用 **Entity** 作为状态容器。View 持有 `Entity<T>` 句柄订阅状态变更。

```
用户操作 (View) ── cx.update(&entity, |state, cx| ...) ──▶ Entity(业务逻辑)
                                                              │ cx.notify()
                                            View 重新渲染 ◀───┘(纯函数,只读 state)
```

没有 channel、没有 `Arc<Mutex>`、没有消息队列。状态更新同步,渲染由 GPUI 调度。
重 git 操作放 `cx.background_executor().spawn(...)`,完成后 `entity.update()` 写回。

### 缓存区块与转圈覆盖层(views/section.rs + views/tick.rs)

GPUI 每出一帧都从根视图起重建元素树、重新排版,**根视图永远不缓存**;让窗口出帧的是:任何视图 notify(沿祖先链标脏到根),
以及**上一帧渲染时读过的任何 Entity** notify(GPUI 自动记依赖)。gtree 的界面几乎都是 `impl RootView` 的方法,所以要省 CPU
就得让每帧真正重建的部分小:

```
RootView(外壳:工具条、状态栏、红绿灯、浮层;每帧都重建,很薄)
 ├─ Section::Sidebar  ─┐ 缓存视图:没被标脏就复用上一帧的排版和绘制
 ├─ Section::Main      │   订阅 RootView —— RootView notify 时整块重建
 │    └─ TerminalView ─┤   (TerminalView 本身也缓存;实测它输出时只重画它自己,Main 整块复用)
 ├─ Section::Files    ─┘
 └─ SpinOverlay        每 80ms 画一次所有转圈 / 铃铛,只标脏它和 RootView
```

- **数据流**:区块读到的非视图 Entity(`WorkspaceState` 所有项目、`HistoryState`、`NetworkState`、`FileBuffer`、终端)
  变化时都要让 RootView notify —— 缓存视图不会因为读过的普通 Entity 变化而失效。输入框、编辑器、终端视图本身是视图,不用管。
  全局状态(设置、更新卡片、远程)改完一律 `refresh_windows()`,它跳过所有缓存。
- **终端**:外层要的(标题认出的状态、话题、退出、手机在操作)存在 `TabGuard.outer`(`OuterState`),终端的观察者只在这些变化时
  notify;渲染只读这份,不碰终端 Entity,看不见的标签输出时窗口不出帧。
  标题里拿不到「在不在、聊什么」的 agent(`AgentProvider::title_reports_session` 为 false:Codex、Antigravity)的标签名也缓存在标签上
  (`TabGuard.alt_name`):`agent_watch` 每轮(2 秒)hook 状态读好后 `refresh_tab_names` 算 —— hook 报的最近一句提问,其次续接会话的标题
  (`resumed_titles`,后台按会话 id 查会话索引 / agy 的 transcript,索引被占着就下一轮再来),变了才 notify。取名顺序:标题话题 → 这个 →
  `<agent> N`。这类标签拿不到状态时按「开着、空闲」算(`ai_terminal::tab_phase`),侧栏照样出灰色子行;Claude 不受影响(标题认不出 = 已退回 shell)。
- **会话恢复补 id**(`views/session_restore.rs`):hook 没报过会话 id 的 agent 标签记成 `agent` + 空 `session` + 起的时间 + 最近几次按回车的时间
  (`Terminal::submit_times`,用户输入里带 `\r` 的时刻,括号粘贴不算)。启动读记录时按 (agent, 目录) 分组,拿 `AgentProvider::prompt_log`
  (agy:`~/.gemini/antigravity-cli/history.jsonl` 的 timestamp + conversationId)对时间(`match_sessions`):一句提问 5 秒内只有一个标签按过回车
  才算它的,同一段认到两个标签都不要,组里只有一个、又没按过回车的取它起之后最近的一段;补出来的按 `resume_command` 接回。补不出来的开回 shell,
  标签记着 `restore_hint`,终端下方提示「要接回最近的对话吗?」,点了用 `continue_command`(agy `--continue`、codex `resume --last`)原位替换;
  用户在那个 shell 里按过回车就不再提示。
- **转圈**:区块里的 `tick::anim_icon` 只占位、在 paint 时把位置 / 裁剪框 / 颜色登记到当前视图名下;区块重画时先清自己的登记。
  `SpinOverlay` 在外壳上(主体之后、浮层之前)按节拍画出登记的图标并排下一拍。叠在滚动内容上面的东西(侧栏吸顶标题)用
  `tick::occluder` 标出,和它相交的转圈不画。不在区块里(没登记成宿主)的 `anim_icon` 照旧自己画、通知所在视图。

## 关键数据结构(跨层通信的「合同」)

定义在 `gtree-core`,被 `gtree-ui` / `gtree-ai` 共用,**不做序列化**,直接传 Rust 类型。

```rust
// graph.rs —— commit 节点 + 图形布局
pub struct CommitNode { oid, parents, message, author, timestamp, refs, diff_stat, lane }
pub struct GraphRow  { node_lane, node_color, edges: Vec<GraphEdge>, lane_count } // 逐行连线,适配虚拟滚动
pub struct GraphEdge { from_lane, to_lane, from_y, to_y, color }

// diff.rs
pub struct FileDiff { path, status: ChangeStatus, insertions, deletions, hunks: Vec<DiffHunk>, binary, old_text, side: Option<DiffSide> }
pub enum DiffSide { Staged, Unstaged, Conflicted } // 只有未提交改动有;部分暂存的文件两边各一份,按 FileDiff::key() 区分
pub struct DiffResult { files, left_oid, right_oid, truncated }

// worktree.rs
pub struct WorktreeInfo { name, path, branch, head, is_main, is_locked, is_dirty, change_count, ahead, behind }
```

## Graph 提交图

- `graph::load_graph_filtered(repo, limit, branch)`:以**全部分支 tip + HEAD**(或指定分支)
  为起点 `rev_walk`,按提交时间倒序取 `limit` 条 —— 只从 HEAD 出发只能看到一条主链。
- `graph::layout(nodes)`:经典 `git log --graph` 泳道分配,产出每行的连线段(顶半段 + 底半段),
  自包含,适配 `uniform_list` 虚拟滚动。UI 用 GPU canvas + `PathBuilder` 逐行绘制贝塞尔连线。

## 自动拉取与本地监听(state/workspace.rs)

- **自动拉取**:激活的 workspace tab 立即 `git fetch --all --prune`,并每 180s 定时拉取;
  拉到新引用则静默刷新分支与 ahead/behind,状态栏记录「上次更新」时间。
- **队友可见(gtree-net/src/team.rs,todo E0)**:同一次拉取里顺带做(`load_team`,后台):仓库开了
  `gtree.shareLive`(仓库 git config,hook 子进程与界面读同一份)就先 `publish_all` —— 每个 worktree 进行中的
  改动(未提交 + 已提交未推送)用检查点同一套临时 index 拼成树,`commit-tree -p HEAD`(作者 = 用户本人,说明只有分支名)
  强推到远端 `refs/gtree/live/<邮箱>/<分支>`(`--no-verify`,不是分支、不触发 CI);没有进行中的就删掉自己那条。
  多人仓库(开着,或最近 30 天有别人提交)再 `fetch --prune +refs/gtree/live/*:refs/gtree/team/*`(只读,没开也拉,
  界面没开时只露名字)。每轮 AI 结束的 `gtree checkpoint` 后台进程也会推一次。结果存 `Workspace.team`(`TeamView`)。
  不靠 3 分钟一次的拉取:本地监听发现工作区 / `.git` 变了,停顿 10s 后推一次(`team_dirty_at`);窗口在前台的多人仓库
  另有 30s 一次的「队友」循环(`start_team_loop`,只动 `refs/gtree/*`)—— 实测改完约半分钟队友那边自己出现。
  `gtree team-sync <仓库>` 立即推 + 拉一次并打印队友(手测用)。
- **队友之间的身份、签名与加密(gtree-net/src/team_crypto.rs)**:通道是团队自己的 git 仓库,传输有 https / ssh 加密,
  但仓库里任何有推送权限的人和托管方都能推一条自称「某人」的东西(git 作者字段谁都能填)。所以内容本身带签名:
  - 每人一把钥匙,按 git 邮箱(`~/.gtree/team-keys/<邮箱>.key`,0600,32 字节种子派生 ed25519 签名钥 + x25519 收信钥);
    公钥连名字自签名后推到 `refs/gtree/keys/<人>`,拉到 `refs/gtree/peerkeys/*`。
  - **第一次见面就记住**(`~/.gtree/team-keys/known.json`,同 ssh 记指纹):之后身份变了,那个人的快照、留言一律不收,
    「队友」里显示新旧指纹 +「确认是本人」。
  - 快照提交说明带 `Gtree-Time` / `Gtree-Sig`(签 谁 / 分支 / 树 / 父 / 时间),验不过不显示、不参与撞车判断。
    换了钥匙的,内容没变也重签重推(`signed_by_current_key`)。
  - 留言:一次性 x25519 + 收件人收信钥 → ChaCha20-Poly1305 加密,发件人签名;收件端验签、解密、核对收件人 / 编号 / 时间
    (7 天内、不超前 1 小时)、处理过的编号不再认(防重放)、每位队友最多 20 条待处理(防刷屏)。验不过的连远端一起删、记成拒收。
  - 身份里的邮箱带签名、必须转得出 ref 名;界面名字旁边显示邮箱(名字谁都能起)。`tell` 按邮箱 / ref 名 / 名字
    一起找候选,多于一个就报重名 —— 不让「精确匹配优先」被人用同名身份抢先截走留言。
  - 队友写的字(名字、分支、文件名、留言)一律 `clean()`:去控制字符、ESC、文字方向符、零宽字符、Unicode 标签字符
    (人看不见、AI 读得到)、变体选择符;进 AI 前再 `defang` 换掉冒充的 `[gtree]`。粘贴进终端时所有 ESC 去掉,
    终端没开括号粘贴就不打字。
  - 防挤占 / 拖慢:先只看 ref 名按人分组,不认得的人发的留言直接拒收删掉,每人只验最早 20 条 / 最多 10 条分支;
    对象超过 64KB 不读;没开「队友」时只拉身份、不拉别人的快照。签名里的「哪个仓库」取主分支第一父链的根。
  - 记住的身份表读不出来时(`Trust::Unavailable`)一切先停,不删任何东西。
  - **防不住的**:某人还没开启「队友」时,别人可以抢先用他的邮箱注册身份(TOFU 的固有限制,ssh 同理)。缓解:
    本人开启时发现远端的「我」不是自己的钥匙,界面提醒本人告诉队友;大家看到的是「身份变了」要确认。
  - 团队版走服务器时这一层照样保留 —— 服务器也伪造不了队友。
- **本地变更监听(双触发源,统一节流,按改动大小分两条路)**:1.5s 轮询循环检查两个信号:
  - **`.git` 签名**:stat `.git` 关键文件(index/HEAD/refs/logs/...)的 mtime,覆盖
    commit / checkout / stage / 远程更新——这些动 `.git`。变了就**全量**静默重载(worktree 列表、分支、
    提交图、全部 status),并清掉忽略规则缓存(换分支会换 `.gitignore`)。
  - **工作区改动路径**:`notify`(macOS FSEvents / Linux inotify)递归监听项目根,外加根外面的
    linked worktree(全量刷新后 `sync_fs_watch` 对一遍)。回调只把路径攒进 `fs_events`(`.git` / `target` /
    `node_modules` 当场扔掉;一批超过 2 万条算 overflow,所有 worktree 轻量刷一遍)。**纯工作区改动
    (改代码 / 加未跟踪文件)不动 `.git`,只能靠它发现**(类 GitKraken「改完即显示」)。轮询循环取走一批后
    在后台过 `gtree_core::fs_filter`:① 按最长前缀归到 worktree(`.claude/worktrees/agent-*` 归它自己;落在
    `.git` 里、没登记的 `.claude/worktrees/…` 不算);② 按那条 worktree 的忽略规则(gix excludes:各级
    `.gitignore`、`info/exclude`、`core.excludesFile`,自己或任一上层目录命中即忽略;已跟踪的文件照算)过滤,
    规则每条 worktree 一份缓存,批里出现 `.gitignore` 就重建那条。剩下的只对受影响的 worktree 做**轻量刷新**
    (`refresh_worktrees`):`worktree::refresh_changes`(`git status` + 有改动时数行)更新侧栏「+N −M」,
    是当前那条再刷工作台 status 和文件树;重叠用 `OverlapCache` 只重读这几条的未暂存文件,分支间已提交的文件按
    双方 tip 缓存。worktree 列表、分支、提交图不动。被忽略文件的变化什么都不刷 —— 唯一例外是文件树里**展开着的
    被忽略整目录**(懒加载的),里面有变化只重建文件树。轻量刷新同一时间只跑一轮,期间来的合并到下一轮。
    监听句柄存在 Entity(`_fs_watcher`),drop 即停。
- **reload 拆快/慢两趟**:`reload_inner` 先算 graph / 分支 / worktree / 工作台状态(gix 进程内,
  廉价)立刻写回刷新;`reload_merge_state` 把 `detect_overlaps` + `merged_refs`(逐分支
  `git merge-tree` 试合并,可达数秒)抽到独立后台任务,算完单独 patch 角标,不阻塞主视图。
  `merged_refs` 以 `refs_signature`(refs/heads + refs/remotes + packed-refs 的 mtime)为缓存键,
  仅在分支 ref 变动时重跑——故工作区改动触发的高频 reload 不会反复起试合并子进程。

## 分支的 MR(core/mr.rs + state/workspace.rs)

- 平台上的 MR / PR 状态(未合并 / 已合并 / 关掉了)、编号、链接、标题,走用户本机的 **`glab`(GitLab,含自建)/ `gh`(GitHub)**:
  和写操作 shell 调系统 git 一个道理 —— 继承用户自己的登录态,gtree 不存 token、不加权限。按 origin 的主机认平台
  (含 github → gh;含 bitbucket → 不查;其余按 GitLab)。
- 命令放进用户的**登录 shell**(`$SHELL -lic`)跑:从 Finder 打开的 .app 没有用户的 PATH 和 `GITLAB_TOKEN`。
  所有分支拼成一段脚本、一次 shell 调用(登录 shell 起一次要半秒多),每条分支前打一行 `@@GTREE_MR@@ <下标>` 分隔
  (shell 启动时可能先打印 motd 之类,按分隔行切就不受影响);30 秒超时杀掉。实测 6 条分支 5 秒多。
- 每条分支只取最新的一个 MR(平台按更新时间倒序)。没装、没登录、网络错都静默返回空 —— 界面上就是没有 MR 标记;
  一次查回空时不清掉之前查到的(一时的网络 / 登录错不该让图标全消失)。
- 什么时候查(`Workspace::reload_mrs`,防重入):启动、worktree 的分支集合变了(文件改动触发的 reload 不查)、
  每次自动拉取之后(平台上合了 / 新建了 MR,本地 ref 不一定变)。结果在 `Workspace.mrs`(分支名 → `MrInfo`)。
- 用在两处:侧栏分支那一行行尾的图标(悬停浮层可点开链接)、开始页的 MR 事实;两处都**以 MR 为准判「已合并」**
  (squash 合并、还没拉取时 git 的试合并不一定认得出)。

## Agent 状态(core/agent.rs + state/workspace.rs)

并行多 worktree 跑 AI 时,「它在干嘛、卡住没有」比「它改了什么」更急 —— 后者快照已
解决,前者原先完全看不见。链路刻意做成**单向、无连接**的:

```
Claude Code hook ──stdin JSON──▶ `gtree agent-event`(一次性进程,~8ms)
                                        │ 原子写(tmp + rename)
                                        ▼
              <common_dir>/gtree/agent-<worktree>--<会话>.json(每个会话一份)
                                        │ RootView 的 agent_watch 每 2s 在后台扫所有项目
                                        │ (先比目录 mtime 签名,没变且 10s 内解析过就不再解析)
                                        ▼
       一份快照 ──┬─▶ RootView.agent_watch(按 worktree 汇总:通知、待处理角标、协作视图)
                  ├─▶ WorkspaceState::set_agent_sessions(按项目分发)──▶ agents / agent_sessions ──▶ 卡片、侧栏、⌘Y「开在哪」
                  └─▶ agent_watch::sessions_snapshot(静态快照)──▶ 手机服务的 build_agents(后台线程)
```

**为什么是文件而不是本地 HTTP 端口**(某些同类工具的做法):零新依赖、零端口、
零 token,不引入可被本机任意进程打的接口;GUI 没开时事件照样落盘,开了就能看到;
与快照同一套存储惯例,worktree 删除时随 `.git` 一起消失。代价是延迟取决于轮询
(≤2s),对「看一眼 agent 在干嘛」完全够用。**同一批状态文件只有 agent_watch 一处在读**(以前 workspace 在主线程
1.5s stat / 10s 解析、agent_watch 2s、手机服务 1.5s 各扫一遍,⌘Y 浮层每次重画还要再读一遍);新地方要用就读这份快照,别再自己 `load_sessions`。

- `core/agent.rs` 只做两件事:把 hook payload 映射成 `(AgentPhase, detail)`(纯函数,
  有单测),以及状态的原子读写。**不认识 UI,也不认识 Claude 以外的东西** ——
  `agent` 字段留了扩展位,以后接 codex 不用改存储格式。
- 轮询**不搭 git 变化的顺风车**:agent 在「思考中 / 等你授权」时通常没动任何文件,
  跟着 `.git` 签名走会等到它真改了东西才更新,而「卡住了」恰恰最该立刻看到。
  故 agent_watch 对状态文件目录有自己的 mtime 签名(`agent::signature`)。
- 失联降级:`Working`/`Tool` 超过 `STALE_SECS`(10 分钟)没更新即按 `Idle` 显示,
  避免 agent 被 kill 后卡片永远转圈;`Idle` 不设过期。
- **按会话存、按 worktree 汇总**(B8 第 1 步,2026-10-09):一个 worktree 可以开好几个 claude tab,
  原先每个 worktree 一份文件,各 tab 的事件互相覆盖,任一个 SessionEnd 就把整份删掉。现在每个会话一份,
  SessionEnd 只删自己的;`load_all` / `load_for` 从中挑**代表**(等你 / 出错 > 在跑 > 空闲,同档取最近更新),
  卡片、侧栏、`ask` 照旧按 worktree 用。要看全部会话(判断某个会话是不是正开着)用 `load_sessions` /
  `sessions_for`。代价:以前下个会话一来就覆盖掉残留,现在没人覆盖 —— 读取时清孤儿(`is_orphan`):目录已删的、
  开它的 gtree 已不在的删;**记了进程号的只看进程**(还在、且可执行文件路径看得出是 claude / codex 才算 —— 防进程号复用;
  开着没人理的 claude 一天多没事件也不删,否则历史里会被当成能续接),**没记进程号的**才按一天没有任何事件删(`ORPHAN_SECS`)。旧版 `agent-<worktree>.json` 在该 worktree 下次来事件时迁走
  (同会话的接着计轮)。
- **关 tab 即清**:关掉 / 替换内嵌终端 tab 时 claude 是被 SIGHUP 结束的,SessionEnd 不一定来 —— 不清的话,
  关时正「等你授权」的会话会让卡片一直显示等你,历史里也一直「正开在别的终端里」接不回来。所以起终端时注入
  `GTREE_TAB=<gtree 进程号>-<序号>`(hook 继承 claude 的环境,`agent-event` 记进状态的 `tab` 字段);
  tab 对象(`views/ai_terminal.rs` 的 `TabGuard`)drop 时 `forget_tab` 删掉它的状态,3 秒后再删一次
  (SIGHUP 后的最后一次 hook 可能又写回来)。gtree 崩溃 / 被 kill 来不及 drop:读取时标记里的进程已不在
  (`kill(pid, 0)`)就当孤儿。
- **进程号 + 开在哪**:`agent-event` 在 SessionStart(以及还不知道时的 UserPromptSubmit)扫一次 `ps` 全表,
  从自己往上找第一个叫 claude 的祖先当 `pid`,再往上第一个 gtree / `.app` 当 `host`(没有 .app 的记最外层进程名,
  如 tmux)。用户自己终端被直接关掉、SessionEnd 没来时,读取发现 `pid` 已不在就删;工作台每 10 秒无条件重读一次
  (文件没变、签名看不出来)。没有 `pid` 的旧状态仍靠 SessionEnd + 一天超时。状态栏据 `host` 显示
  「iTerm 里开着 1 个 AI」(`agent::host_name`),本窗口 tab 里的不算(`agent::in_this_process`)。
- **被迫停下(中断识别,交接 P1,`core/interrupt.rs`)**:Claude Code 这一轮因 API 错误结束时**不发 Stop,发 `StopFailure`**
  (payload:`error` 类型 + 可选 `error_details` + `last_assistant_message` = 那句错误原文;输出、退出码都被忽略)。注册在 `HOOKS`
  (`Script::Agent`,matcher 空;`ADDED_LATER` 里,老安装启动时按 `NewHooks` 自动补)。`HookAdapter::interruption(payload)` 认出
  `Interruption { kind, message, resets_at, at }`,`kind` ∈ 额度用完 / 限流 / 断网 / 登录过期 / 账号用不了 / 对话太长 / 其他
  (Claude 认 StopFailure;Antigravity 认 `terminationReason: ERROR`,只按原文归类;Codex 没有对应事件,None)。
  hook 只给了类型、没有原文或恢复时间时,`apply_event` 在**这一次** `agent-event` 里读会话记录**末尾 ≤64KB** 的最后一条
  `isApiErrorMessage` 记录补全(和 hook 相差 10 分钟以上的不用)。「resets 5am (Asia/Shanghai)」按事件时刻之后最近的那个钟点算,
  时区用 jiff(gix-date 已带,不多编)读系统时区库,没写 / 认不出用本机时区。结果存进 `AgentState.interruption`(serde default,
  老文件照读),`phase = Error`;**只有下一次 UserPromptSubmit 清**(SessionStart / 重启后接回 / Stop / 空闲提醒都不清,phase 也保持 Error),
  会话结束 / 关标签时整份状态删掉。agent_watch 快照、手机服务拿到的 `AgentState` 原样带着它。耗时:release 下一次 StopFailure 的
  `apply_event` ≈0.29ms(其中识别 + 读末尾补全 ≈0.03ms,10MB 会话记录),不加任何轮询或定时器。

## 内嵌终端(crates/gpui-term + views/ai_terminal.rs)

AI tab 右侧是真正的 `claude` 跑在内嵌终端里。之前试过用 stream-json 自己画对话面板,
可要和终端体验一致,就得把 Claude Code 的每个交互(plan mode、选项提问、`/` 命令的选择
界面、MCP 管理…)都重做一遍,而它每周都在加;内嵌终端是一次性投入,之后免费跟上。
那套面板已整体删除。

`gpui-term` 是**独立的包**(MIT OR Apache-2.0,只依赖 `gpui` 与 `alacritty_terminal`),
别的 GPUI 应用也能直接用。分工:

| 层 | 谁做 |
|---|---|
| 终端协议解析、字符网格、回滚、PTY | `alacritty_terminal`(现成库,不自己写) |
| PTY 事件接进 GPUI、回答终端查询、输入 / 粘贴 / 选区 / 尺寸 | `gpui-term/terminal.rs` |
| 绘制(背景块合并、文字段强制单元格宽、宽字符、光标、输入法) | `gpui-term/element.rs` |
| 键盘、鼠标、复制粘贴 | `gpui-term/view.rs`、`keys.rs`(纯函数有测试) |
| 看不见的终端把老回滚行冻成紧凑格式、要用时解冻(省内存) | `gpui-term/frozen.rs`(纯函数有测试) |
| 终端尺寸归电脑还是手机(默认电脑;手机显式接管、电脑一用即收回;换尺寸防抖 800ms)| `gpui-term/size_owner.rs`(纯状态机有测试)→ `Terminal::{remote_resize, remote_release, desktop_claim}`,手机侧见 mobile.md 第八节 |
| 哪个 worktree 一个、怎么起、配色跟主题 | gtree 的 `views/ai_terminal.rs` |

**回滚的内存**:alacritty 网格每格 24 字节、一行按整行宽分配,100 列 × 1 万行约 24MB。开着远程访问时 Claude Code
走经典渲染、输出都滚进回滚区,所以每个标签迟早涨到这个数。`Terminal` 记下视图最近一次布局它的时间(`resize` 每帧都调),
60 秒没布局(看不见)就在 30 秒一次的定时里把超出最近 1000 行的老回滚打包进 `Frozen`(一行只存写过的格子的字符 + 样式段,
约为原来的 1/7–1/10),再让 alacritty 删掉;布局、改尺寸(含手机接管)、翻动、搜索、开始选区、时间线第一次同步之前原样推回去。
冻和解冻都只动回滚区最前面,所以「回滚 + 屏幕」的下标会整体挪 —— `Frozen::head` 记累计挪了多少,`Timeline::sync_head` 跟着挪。
往上翻着、有选区、在搜索、备用屏时不冻;`Terminal::text()` 不含冻着的行(要全文先让它显示)。

几个实测才知道的点(细节见 CLAUDE.md 踩坑):
- 终端程序会**查询**背景色等(OSC 11),必须回答 —— Claude Code 靠它决定深浅配色。
- 起 claude 用 `$SHELL -lic 'claude; exec $SHELL -l'`:交互 + 登录才读 .zshrc,PATH 才完整;
  先起 shell 再往里写 `claude` 会被回显,还会触发 zsh 的「行尾无换行」标记。
- gtree 从 Claude Code 会话里启动时会继承它的标记变量,子 claude 以为自己是子会话、
  关掉记录保存 —— `main.rs` 启动时清掉(`forget_parent_claude_session`)。
- 快捷键:终端的 key context 是 `"Terminal"`,gtree 的 `ctrl-p` / `ctrl-f` 与
  gpui-component 的 `tab` 在这个 context 里绑到 `NoAction` 让路。

## Claude Code 历史会话(core/claude_sessions.rs)

回答「这个仓库以前有过哪些 Claude Code session」。数据是 Claude Code 自己落的
`~/.claude/projects/<启动目录编码>/<sessionId>.jsonl`(`$CLAUDE_CONFIG_DIR` 优先)。

- **按 `cwd` 归属,不按文件夹名**:文件夹是**启动目录**,从上级目录启动的 session、
  别的 worktree 的 session 都在别处;文件夹名还不能反推路径(`/` 与 `.` 都编码成 `-`)。
  所以扫全部文件夹,每条记录按自带的 `cwd` 聚合。
- **解析与仓库无关,查询时才过滤**:索引里按 cwd 分组存时间范围、分支、提问数、
  首条提问;`sessions_under(roots)` 再挑 `cwd` 落在 roots 之下的(按路径分量比,
  `/a/gtree-x` 不会被算进 `/a/gtree`)。一份索引服务所有仓库,新增 worktree 不用重扫。
- **增量**:每个文件记已解析到的字节偏移(总在换行符之后),`refresh` 只读新增部分;
  末尾没写完的半行留到下次 —— 吞掉它的话,写完后那一行就永远丢了。文件变短视为被重写,
  从头再来;Claude Code 只追加,所以不看 mtime。
- **只展开需要的字段**:记录里有大段工具输出和 base64 图片,`message` / `attachment`
  先留成 `RawValue`,只有可能是真人提问的才展开。
- **磁盘缓存**(`with_cache`,位置 `SessionIndex::default_cache_path()` = `~/.gtree/session-index.json`,0600):以前的判断是「600MB 约 0.5s,不用缓存」,
  但记录会越攒越多 —— 2026-11-26 实测 6.6GB / 2600 个文件,每次启动从头解析 release 要 7–10 秒、调试版半分钟,
  ⌘Y 一直「读取中…」。现在把每个文件的(偏移, 聚合)成对存盘,启动先读缓存再增量补读:出列表 0.17s(调试版 0.33s)。
  两者成对存,所以缓存旧了也只是多补读几行、结果不会错;格式版本 `CACHE_VERSION`
  —— **改了 `ingest*` 的解析结果就加一**,旧缓存作废重建。`refresh` 自己不写(91MB 序列化要 0.9s、调试版好几秒,
  别挡在出列表的路上),`state/history.rs` 出完列表再在后台 `save_cache`(这个进程第一次立刻写,之后至少隔 60 秒)。
  写的时候先写临时文件再改名,几个 gtree 实例同时写也不会坏。调试版另给 `serde_json` 开了 opt-level 3。
  **只收 Claude 的索引(`gtree mcp` / `gtree call` 里「问」找对方会话的 `ask::target_of`、`gtree claude-sessions`)读同一个缓存、
  但不写回**:它没配 Codex / Antigravity 目录,写回去会把缓存里那两家的部分冲掉。以前它们每次都从头解析(release 6 秒),现在 0.2 秒。
- **一个界面进程只有一份索引**(`state/history.rs` 的 `shared_index()`,`OnceLock`):⌘Y 历史和协作视图(「哪些 worktree 有会话可问」,
  `has_sessions_under(.., Agent::Claude)`)共用。以前协作视图自己建一份、不带缓存,第一次打开要从头解析 6–10 秒,还常驻第二份内存。
  锁只在后台线程的 `refresh` / 查询 / `save_cache` 时持有;两边都按 60 秒节流写缓存。
- **不存小写副本**:消息原文 3.5 万条 / 83MB(2026-11-26),以前每条另存一份 ASCII 小写的 `folded` 供不区分大小写搜索,常驻翻倍。
  现在搜索词编成「ASCII 不区分大小写、关掉 Unicode」的 regex 字面量(`CiTerm`),直接在原文上找:只折 ASCII、字节长度不变,
  命中偏移就是原文偏移,片段截取不受影响;中文按字节原样比。实测索引常驻 212MB → 111MB,全量搜一个词 3–10ms(和以前一样)。
- **「真人提问」的判定是实测出来的**:type=user 的记录里绝大多数是工具结果;
  `<…>` 开头的是系统包装;助手干活时插进来的消息不是 type=user,而是
  `queued_command` 附件(且要排除 `origin.kind = task-notification`)。
- 只取 `<文件夹>/<id>.jsonl` 这一层;`<id>/subagents/*.jsonl` 是子 agent 过程记录,
  归属父 session。只读,绝不写 `~/.claude/`。
- **回放 = 只显示的终端**:`load_transcript` 把 jsonl 还原成对话条目(内容块的解析与归并
  在 `core/transcript.rs`:连续回复并成一段、工具结果按 id 回填;真人提问、插话、压缩摘要
  由本模块判定;结果没回来的工具调用标 `Interrupted`),`transcript::to_ansi` 再排成和
  Claude Code 一样的终端文本(`❯` 提问、`⏺` 回复与工具、`⎿` 结果、红绿 diff,长输出截断),
  喂进 `gpui_term::Terminal::display`。为什么不在 `claude --resume` 出来的屏幕里看:
  它只画摘要 + 最后一轮,终端内容里没有整段历史(见 CLAUDE.md)。
- UI:`state/history.rs` 持有索引(`Arc<Mutex<_>>`,后台持锁刷新),刷新中又来新请求
  时排队、并**丢弃这轮结果**(那是上一个仓库的);回放读完时若用户已改选别的,也丢弃。
  `views/chat.rs` 左栏 `uniform_list`;回放终端由 `views/ai_terminal.rs` 的
  `ensure_replay_term` 按会话建一次,离开回放即丢弃。
- **搜索**:增量解析时顺手把提问与回复原文(不含工具输出、thinking)连同 jsonl 行号存进
  按 cwd 分组的聚合,常驻内存 —— 实测 634MB 原始记录里对话文字只有 4.5MB。查询是内存
  子串匹配:多词 AND、ASCII 不分大小写(只折 ASCII,字节偏移不变,命中位置直接映射回
  原文截片段;中文无需分词)。63 个 session 内单次 <1ms。不用 ripgrep 扫原文件(命中
  落在工具输出 / base64 里、JSON 转义对不上),也不用 tantivy(中文要分词器,这个量级多余)。
- **分组**:core 返回逐条命中,`state/history.rs` 按会话分组(先拿全再分,先截断会丢
  会话),左栏一个会话一行。
- **跳转**:从搜索结果点开时,回放终端里用同样的词做回滚搜索(`Terminal::find`,任一词
  命中、不分大小写)并定位到第一处;查找栏 ↑↓ 是 `select_match`。终端搜的是排版后的全部
  内容,所以命中数会比左栏(只算提问与回复)多 —— 工具调用里的也算上了。窗口宽度变了
  内容重新折行,终端自己重搜、把当前那处重新摆进视野。
- 左栏拖宽用 GPUI 原生拖拽:把手 `on_drag(SidebarDrag)`,整个 AI 区域 `on_drag_move`
  按鼠标 x 算宽度。没用 gpui-component 的 resizable 面板组 —— 它接管整个容器布局,
  而外层布局一变就可能踩到截断文字的测量坑(见 CLAUDE.md)。
- 出口:`gtree claude-sessions [--search <q>]`(JSON)、AI tab 左栏;给 agent 的入口待做(todo B6)。

## 文件浏览(core/filetree.rs + 主区域左侧面板)

能看能改,但不往 IDE 方向长(没有补全、多标签)—— 顺手改一行不用切去编辑器。

**主区域分屏**(`views/panes.rs`):这条线的主页是一棵二叉树(`PaneLayout`,`views/panes/layout.rs`,纯数据、有单元测试):
叶子是一块、带一排标签 `Group { tabs: Vec<PaneTab>, active }`,`PaneTab` = `Term(标记)` 或 `Doc(DocItem)`(文件 / 未提交改动 / 某一轮);
内部节点 = 横(`Row`)/ 竖(`Col`)一刀 + 比例。最多 4 块(`MAX_PANES`)。布局按 worktree 存在 `RootView::main_layouts`。
- **终端归 `WtTerminals` 所有,块里只记 id**(`TabGuard` 的标记;起不来的 `AiTerminal::Failed` 也带一个)。每帧 `sync_panes`
  对齐两边:关掉了的终端从块里去掉(块空了收起)、新开的放进焦点块;`WtTerminals.active`(「当前终端」)和布局双向同步 ——
  外面改了它(侧栏点进来、新开、跳到会话)就把它翻到眼前、焦点给它那块(`synced_term` 记上一帧对上的),反过来焦点块的当前标签是终端时它就是「当前终端」。
  「重启当前」用 `replace_term` 原地顶替;`close_ai_tab` 关掉后把 `synced_term` 设成新的当前终端,免得焦点被拽到别的块。
- **文件标签可以有很多个**:每个文件标签一份自己的视图状态 `FileTab`(`views/file_tab.rs`,按 `(worktree, 块 id, 相对路径)` 记在
  `RootView::file_tabs`:自己的 `EditorState`(滚动 / 选区 / 查找条 / ⌘ 悬停下划线)、Markdown 预览开关、看图缩放、PDF 页面、
  待选中的行);内容是共享的 `FileBuffer`(`state/file_buffer.rs`,Entity,按 `(worktree, 相对路径)` 记在 `RootView::file_buffers`):
  `base`(磁盘上的样子)、`text`(现在的内容)、`version`(从磁盘读进来一次 +1)、`edit_gen` + `last_editor`(改一次 +1、谁改的)、
  `edited`、`note`(冲突 / 失败)。同一个文件开在两块里 / 新窗口里 = 两个编辑器共享一份 buffer:编辑器的 `InputEvent::Change` 写进
  buffer(`edit_from`),别的编辑器下一次画时看到 `edit_gen` 变了且不是自己改的,用 `diff_span` 只把改了的那一段 `replace` 进去
  (光标按改动挪、滚动位置还原,撤销记录不丢);`version` 变了(磁盘重读)才整份 `set_value`。gpui-component 的 `EditorState`
  不能画在两处(只有一份滚动和 `last_bounds`),所以是「一份内容、多份编辑器」而不是共享编辑器。
  同一块里同一个文件只有一个标签;「未提交改动」「某一轮详情」(diff 状态全局一份)整个布局里各最多一个(`PaneTab::unique`)。
  标签拖到别的块时状态跟着挪(`move_file_tab`),布局里没有了的标签每帧收掉(`gc_file_tabs`),没有标签 / 窗口再用的 buffer 放掉。
- **打开到哪**(`PaneLayout::open_doc`):焦点块里已经有这个文件就翻到它;焦点块的当前标签是文档就作为新标签加进去,否则加进
  最近用过的文档块(`doc_pane`,持久化);都没有才往右分出一块。⌘\ 在文件上 = 新块里再开一份同一个文件(`SplitResult::Copied`)。
  「当前文件」(`current_doc` / `RootView::current_file_key`)= 焦点块或最近用过的文档块的当前文件标签,⌘S / ⌘F / ⌘G / 跳到定义 /
  文件历史栏 / 前进后退都按它;`WorkspaceState::file_open` 只是指向它的指针(文件树高亮、提交历史),内容不在工作区里了。
- **关掉有没存修改的文件**:关标签 / 收起一块都走 `change_layout_guarded`:先在布局的副本上做一遍,算出哪些 `edited` 的 buffer
  就没有标签 / 窗口再显示了(`unsaved_lost`),有就弹「保存 / 不保存 / 取消」;保存在关之前写完(写不上就不关、提示留在文件上)。
- **拖放**:载荷 `PaneTabDrag`(标签)/ `FileRowDrag`(文件树、改动列表的文件行)。每块的内容区挂 `on_drag_move` 算落点
  (`zone_at`:靠边 1/4 是边缘,其余中间;**`on_drag_move` 会发给所有挂了监听的元素,先判 bounds**),落点只在变化时写 `drop_hint` 并重画;
  `on_drop` 按落点调 `PaneLayout::drop_tab`。标签条上的标签自己接 drop(`Zone::At`),头部空白处 = 中间。没有拖动了(拖到窗口外松手)就在 render 里清掉。
- **渲染**:每一刀是 flex 行 / 列,两边都是「relative 占位 + absolute 铺满」;分隔条是不占位的绝对定位热区(`occlude`,穿过顶上的标签栏)。
  每块 = 头部(`TAB_BAR_H` 高,顶在窗口最上面的几块用 `drag_region` 兼当标题栏)+ 内容。回放历史画在 `home_pane`(焦点块是终端 / 空块就是它)。
  最大化(临时、不持久化)或某块小到放不下时只画一块。
- **焦点**:点哪块焦点就在哪块(`capture_any_mouse_down`);`ai_focus_pending` / `doc_focus_pending` 在 render 里按焦点块的当前标签分发:
  终端给它的 TerminalView、文件等内容载入后给编辑器、改动给 diff、其余给根视图。
- **持久化**:`~/.gtree/layouts.json` 的 `main_layouts` 键,`{ worktree 绝对路径: PaneLayout }`(serde,UI 自己的数据);布局变了才写,
  `--snapshot` 实例不写。读回时 `PaneLayout::restored`:终端标签去掉,空了的块只留第一块(开始页),不在了的 worktree 丢掉,最多 50 条。
  新分屏时终端那块的比例仍读偏好 `main_split_ratio`(千分比)。
- 文件编辑器默认代码不换行、Markdown 换行(不分块宽,`FileTab.wrap_flipped` 记 ⌥Z 切成相反的标签;横向滚动宽度靠 vendor/gpui-base 补丁按显示宽度算,远处跳转后的横向跟随见 `file_tab::follow_caret_x`);文件块窄(< 560)时不放面包屑;「未提交改动」那块窄时 `doc_narrow`,文件列表让位;块窄于 600 时头部按钮收起
  (文件的收进「…」),标签最窄 120(见 ui.md「主区域分屏」)。
- **在新窗口打开**(`views/file_window.rs`):`cx.open_window` 建一个窗口,自己一份 `EditorState`,内容是主窗口里同一份 `FileBuffer`
  (能改、⌘S 存,和主窗口的标签互相跟着变),窗口回到前台时 `load` 重读(有没存的修改时不覆盖)。`RootView::file_windows` 记着开着的
  (和它用的 buffer,收 buffer 时算它一份),同一文件拿到前面。⌘W:窗口自己 `track_focus` 并接 `CloseActive`;焦点不在里面任何元素上时
  动作只派到窗口根,由 app.rs 里全局的 `CloseActive` 兜底(`is_file_window`)关掉。

**终端里的图片**(`views/image_preview.rs` + `core/claude_images.rs`):gpui-term 提供通用口子 —— 宿主加「也算链接」的正则
(`Terminal::set_link_patterns`,和网址合成一个正则)、接管 ⌘ 点击(`TerminalView::set_link_handler`,返回 true 就不交给浏览器)。
gtree 加图片路径和「[Image #N]」两条规则;「[Image #N]」= Claude Code 存的 `/tmp/claude-<uid>/<工作目录换成的目录名>/<会话 id>/images/N.png`,
会话 id 按 tab 标记去 agent 状态里查(回放时直接知道),查不到就在这个目录最近的会话里按编号找。这是 Claude Code 的内部存放方式,
它改了就退回「找不到」,不会出错。

**普通文件夹(还不是 git 仓库)**:`WorkspaceState.is_git` 每次刷新重算;不是仓库时 worktree 列表就是
`worktree::plain_folder(root)` 一条,分支 / 提交 / status 都空,文件树走 `filetree::scan_plain`(直接扫目录,大目录只报一行、懒读)。
构造时打不开仓库也照样刷新、起文件监听和轮询循环(agent 状态靠它);仓库专属的一套(账本登记、git 监听签名、自动拉取、队友同步)
在 `start_git` 里,`git init`(`GitOp::Init`)后的那次刷新发现变成了仓库再补跑。

**跳到定义**(`core/symbols.rs` + `views/code_nav.rs`):不接语言服务,按名字找。每个 worktree 一份「名字 → 定义」索引,
文件清单取 `git ls-files`(已跟踪 + 没被忽略的新文件),每种语言一份只抓定义的 tree-sitter 查询;按修改时间增量刷新,
刷新在后台对一份拷贝做、做完换进来(5600 个文件首次 2.8 秒、之后 0.1 秒)。当前文件按编辑器里的内容现解析(可能没存盘)。
候选打分:同文件 > import / `use` / `from` 行和光标前 `模块::` `模块.` 限定里提到的模块 > 同目录 > 目录离得近;
第一名没明显胜出就让人选。界面借编辑器自带的 `DefinitionProvider`(⌘ 悬停下划线、⌘ 点击、F12、右键菜单),
但跳转一律由 gtree 接管(`show_document`):目标写成 `gtree:def/<下标>` 的记号,完整候选存在共享的 `NavCtx.last`,
接管时这时编辑器正被 update,要 `window.defer` 到这一轮之后再动编辑器。前进后退的 `NavPoint` 带文件和行。
编辑器自带的 ⌘ 点击依赖悬停结果,滚过一屏后悬停不发(见 CLAUDE.md),所以文件页编辑器外层(`FileEditor`)另接 ⌘ 按下、
补派 `GoToDefinition`;同一下点击两条路都到时 `NavCtx.jumped_at` 去重。同一层也用 `on_action` 接住 ⌘G / ⌘⇧G 做文件内查找。
用 gpui-component 的代码编辑器(`EditorState` + `Editor`):
行号、tree-sitter 高亮、等宽排版、横向滚动、选中复制、Cmd+F 搜索、折叠都是它自带的,
和在编辑器里看文件一样 —— 早先自己用 `uniform_list` 逐行画,行号裁切、比例字体、长行
截断,怎么修都不像编辑器。

**编辑与保存**(`views/file.rs`):`RootView.file_doc` 记编辑器内容对应的 (worktree 目录, 相对路径) 和
载入 / 上次保存时磁盘上的内容 `base`。编辑器每次 `Change` 跟 `base` 比 → 「未保存」;保存走
`filetree::write_text_if_unchanged` —— 磁盘上已不是 `base`(AI 在同一个 worktree 里改了它)就不写,交给用户选。
这是因为 gtree 旁边总有 agent 在改同一批文件,无条件写入会悄无声息地抹掉它的改动。原地写不走 rename,保住可执行位。
注意 `EditorState::set_value` **不发** `Change`(程序灌内容),只有键入 / `insert` 发。真正值得做的不是"又一个文件浏览器",而是
**把 git 状态挂到文件树上**:不点进去就知道哪儿动过、哪儿跟别的 worktree 撞了。

- **清单取自 git,而非遍历文件系统**:`git ls-files`(已跟踪)+ `--others`(未跟踪,逐个文件)
  + `--others --ignored --directory`(被忽略的;整个被忽略的目录只报一行)。和 VSCode 一样几乎所有文件都看得到,
  被忽略的灰着显示、快速跳转不收;被忽略的目录(`target` / `node_modules`)是**懒目录**,展开时才 `read_dir` 一层
  (`filetree::list_dir` + `splice`,展开过的记在 `files_lazy_open`,每次重建树重读插回)—— 建树不遍历它们。
  大仓库下也是几次子进程而不是几十万次 stat。`.DS_Store` / `Thumbs.db` 不显示(同 VSCode 默认 `files.exclude`)。
- **写操作**(新建 / 重命名 / 移动 / 删除):磁盘那一步在 core 的 `fs_ops`(路径一律相对 worktree 根,先过 `safe_rel`:不许绝对路径、
  `..`、空段;新建不覆盖、改名目标已存在就报错,只改大小写除外),删除移到废纸篓走界面层的 `trash.rs`(macOS `NSFileManager
  trashItemAtURL`,不要额外权限;不可用时再确认、`fs_ops::remove` 永久删)。`state/file_ops.rs` 的 `WorkspaceState::fs_op` 在后台做、
  成功后立刻 `reload_status`(树和状态点一起刷新,不等轮询),返回 Task 给 `views/file_ops.rs`:新建的文件直接打开;改名 / 移动时
  `PaneLayout::rename_files` 换标签路径,`file_tabs` / `file_buffers` 换键、`FileBuffer::renamed` 改它的路径(之后存盘写新路径)、
  扩展名变了换高亮、跳到定义看的文件也换,「在新窗口打开」的窗口一起换;删除时 `PaneLayout::close_files` 关掉它(或它下面)的标签。
  在工作区里删掉 / 挪走的已跟踪文件不再出现在树里(`ls-files` 照样列,`build` 按 status 的 `D` 去掉)。
- **编辑器的 git 改动标记**(`views/git_gutter.rs`):`FileBuffer` 记 HEAD 里这个文件的内容 `head`(`diff::head_text`,每次读盘重读)
  和现在内容相对它的 `line_hunks`(`changes`);编辑后防抖 300ms 在后台重算,没存的修改也算。画法是盖在编辑器上的一块 canvas,
  每帧按 `range_to_bounds` 量可见行(和 ⌘ 悬停下划线同一套公开接口),不走文字装饰 —— 那条路会和语法高亮合并、把高亮弄没。
  点标记在宿主元素的 `on_mouse_down` 里按同一套几何判定;「撤销这一块」按当前内容重算一次再用 `diff::revert_hunk` 按字节换回去(一步可撤销)。
- **未提交改动的按块暂存**(`gtree_core::hunk`、`views/diff_view.rs`):`diff::compute_worktree_diff` 用
  `git status --porcelain=v2 -z --no-renames -uall` 列文件,已暂存一份(HEAD 树 → 暂存区,gix 读 index)、未暂存一份(暂存区 → 工作区),
  `FileDiff.side` 标哪边;界面里收起 / 全文 / 选中都按 `FileDiff::key()`(已暂存那份带后缀)记。内容区每块前插一行 `DiffLineKind::Hunk(k)`。
  点按钮 → `RootView::start_hunk_op`(撤销先走 `git_confirm`,要做的那块放 `hunk_pending`)→ `run_hunk_op`:`git_busy` 记进行中,
  后台 `hunk::apply_hunk` **重新读两边、用同一个 `line_hunks` 重算,找到和界面那块完全相同的才做**(对不上 = `HunkError::Changed`),
  按原文字节切出只含这一块的补丁(上下文 ≤3 行且不越过相邻块,计数准,不用 `--recount` / `--unidiff-zero`;文末无换行写
  `\ No newline at end of file`;一边不存在写 new / deleted file),暂存 `git apply --cached`、取消暂存 `--cached -R`、撤销 `-R`(只动工作区)。
  完成后 `reload_status` + `WorkspaceState::refresh_working_diff`(选中不变、`diff_keep_scroll`),`RootView::diff_rows` 见到这批是原地刷新的,
  按 `remember_hunk_anchor` 记下的「那块标题离视口顶多少」对回去,不再滚到选中文件。
  编辑器竖条的「撤销这一块」仍是改编辑器内容、不存盘、基准是 HEAD;和这里共用 `line_hunks` 和同一套「按 `\n` 切、行带换行符」的切法,不另写一套 diff。
- **扁平数组 + depth,不是嵌套结构**:`uniform_list` 虚拟滚动要求等高行,
  扁平化后折叠只是过滤,不用重建树。
- **状态上卷**:目录显示子孙里最值得注意的状态(冲突 > 已修改 > 已暂存 > 未跟踪),
  折叠着也能看出「这下面有改动」;跨 worktree 重叠标记同样上卷。
- 面板放**主区域左侧**而非侧边栏:文件树是跨 tab 的导航(在 Graph 里也能点开文件),
  与 worktree / 分支挤在一起既窄也不搭。与「工具条 + 内容」一列**平级、通顶到底**,
  不挂在某个 tab 的内容区里;收起后不占宽度,展开入口是主区工具条最左的图标按钮。
- 首次加载**只展开顶层** —— 全展开在稍大的仓库里就是一屏几千行;之后用户自己的
  展开/折叠选择一律保留,不被刷新重置。
- 与既有能力的联动:改过的文件可一键跳 Diff 面板(复用工作区 diff,不另写一套);
  跨文件搜索(Cmd+Shift+F)的结果点开后,命中那一行整行选中并滚进视野。

## 界面多语言(i18n/ + prefs.rs)

三种语言:English / 日本語 / 中文。

- **结构**:`crates/gtree-ui/src/i18n/`,一个界面区域一个文件(`sidebar.rs` / `graph.rs` / `diff.rs` /
  `overview.rs` / `workspace.rs` …)。每个文件里是一个结构体(每条文案一个字段)和 `EN` / `JA` / `ZH`
  三个 const 实例;`mod.rs` 把它们拼成总的 `Strings`。**漏翻一条 = 少一个字段 = 编译错误**,
  比字符串 key 安全,也不用运行时查表。带参数的文案是 `fn(..) -> String` 字段(非捕获闭包可以
  直接写进 const)。git 操作名 / 输入提示 / 确认说明是例外:`GitOp` 有四十多个成员,写成
  「每种语言一个 `match` 函数」放进 `fn` 字段 —— `GitOp` 加了成员而某种语言没跟上,match 不完整同样编译不过。
- **取文案**:`crate::i18n::t().graph.copy_hash`。当前语言放在一个**原子变量**里,不挂在 GPUI 的
  `App` 上 —— 后台线程(git 操作的错误、更新器)、没有窗口的子命令(hook 推的系统通知)也要用同一套
  文案,它们拿不到 `cx`。
- **默认语言**:`GTREE_LANG=en|ja|zh`(截图测试用)> `~/.gtree/settings.json` 的 `language` >
  macOS 首选语言(`NSLocale.preferredLanguages` 第一项,`ja*` → 日文、`zh*` → 中文、其余 → 英文)。
  第一次用到 `t()` 时才决定。
- **settings.json**(`prefs.rs`):形如 `{"language":"ja"}`。读写失败一律静默回退默认值;写时整份读出
  改一个键再写回(临时文件 + rename),不认识的键原样保留。
- **切换**:设置面板的分段按钮 → `i18n::set_language`:改原子变量、写 settings.json、
  `app::install_menu_bar` 重设菜单栏(GPUI 的菜单是一次性设进系统的)、`cx.refresh_windows()`。
  这几步都不直接 `update` 窗口,所以从按钮 / 菜单动作里调都安全。`InputState` 的占位文字是
  建的时候给定的,不会跟着变 —— `RootView` 记着「占位文字是按哪种语言设的」,渲染时发现不一致就统一重设。
- **gtree-core / gtree-net 冒上来的中文**:核心层不依赖界面,错误写死成中文。能按类型映射的在界面层映射
  (`OverlapKind`、`LinkAction`、`PendingOpKind` 本来就是英文);写死成字符串的按已知措辞认出来再翻
  (`i18n::core_message`:文件过大 / 二进制 / MR 的几种失败……;`i18n::agent_detail`:hook 写下的
  「编辑 x」「读 x」……;`Network::via`:依赖说明)。认不出的原样显示,宁可露一句中文也不吞信息。
- **不翻译**:日志 / `tracing`、注释、测试、账本里的记录、git 命令自己的输出、`gtree` 命令行子命令的终端输出。
- **发给 agent 的文字:中英二选一,不走 `t()`**。撞车提醒、会话开头注入(谁在干什么 / 上次进展 / 可复用 worktree /
  队友在改的)、留言箱、报错归因、队友留言的转述、MCP 的说明与工具描述 / 返回、「问」的提示词 —— 都在 gtree-net
  里写成中英两份,用 `gtree_net::tr(中, 英)` / `gtree_net::en()` 选。开关是进程级的 `gtree_net::set_english`:
  `main` 开头(所有子命令之前:agent-event / edit-guard / session-context / mcp)和 `i18n::set_language` 里按界面语言设,
  **中文界面 → 中文,英文 / 日文 → 英文**(英文 agent 读得最稳)。gtree-core 写进状态文件 / 账本的固定中文
  (`tool_summary` 的「编辑 x」、阶段名、依赖依据)给 agent 看时由 `look::detail_text` / `phase_label` / `via_text` 翻。
  **按文字内容做判断的地方两种语言都要认**:自动通知的开头 `[自动]` / `[auto]`(`guard::is_auto`,
  `Ledger::tell_peers` 的 SQL 两个都排除)—— 账本里可能留着切语言之前写的。测试里用 `set_english` 只影响当前线程(并行不串)。
  例外:`gtree --help`、`install-claude` / `uninstall-claude` 是给人看的,走 i18n(`i18n/claude.rs`,随系统语言,
  `GTREE_LANG` 可覆盖)。
- **加一条新文案**:在对应区域文件的结构体里加字段,三个 const 各写一份(英文按 macOS HIG:菜单
  Title Case、按钮 / 说明 sentence case;日文按 macOS 日文界面与开发者工具的惯用说法),界面里用
  `t().区域.字段`。新区域:新建文件 → `mod.rs` 里 `pub mod` + `Strings` 加字段 + 三个 static 各接上。

## 首次启动引导(views/onboarding.rs + clip_player.rs + backdrop.rs)

界面与交互见 [ui.md](ui.md)「首次启动引导」,设计稿在 `marketing/onboarding/`。

- **状态是 Global**(`Onboarding`,和 `SettingsPanel` / `PrivacyNotice` 同一模式):引导属于整个 app,
  设置面板、`start_update_checks`(手里没有 RootView)都要能打开 / 查询它。
- **生命周期**:
  1. `init_first_run`:`app::run` 里**建窗之前**判定(`decide` 是纯函数,有单元测试)。必须早 ——
     带 `--repo` 启动时建窗那一刻就会写 `recent.json`,晚了会把新用户认成老用户;也让紧接着的
     `start_update_checks` 一定看得见它。要弹就挂一个 `Pending` 状态,并把标记先写成 0(弹过没看完)。
  2. `start_pending`(`open_main_window` 末尾 defer):进入 `Capturing`,等 250ms 让主界面真正上屏,
     主线程截图(`capture::own_window_rgba`,CoreGraphics 直接缩到窗口宽度的 1/4)→ 后台
     `backdrop::looks_usable` 判定 + `fast_blur(σ=8)` + 饱和度 ×1.25 → `Shown`、开始进入动画。
  3. `covers_main`(打开且进入动画已收敛):RootView 的 render **开头直接返回**「背板 + 卡片 + 拖动条 + 设置面板」,
     不建主界面。进出场动画期间主界面照常渲染在下面(背板按 appear 淡入,底下要有东西)。
  4. `close`:写 `"onboarding": 1`,退出动画收敛后 `teardown`:`drop_image` 释放背板与播放器的纹理、
     焦点还给 RootView、依次跑 `when_closed` 登记的回调(匿名统计告知卡片)。
- **动画**:`page_pos` / `appear` 两个量按 CLAUDE.md 的阻尼插值(k=0.22、16ms、ε=0.004),一个循环一起推,
  收敛即停;循环里 `cx.refresh_windows()`。`shown`(正在显示的页)只在 `|page_pos − page| < 0.5` 时
  换到目标页 —— 文字 / 动图的透明度、滑动量都由 `page_pos − shown` 算出,连按 → 或跳页时不会为中间每页建播放器。
- **ClipPlayer**(独立 Entity):不能直接 `img(动画 webp)` —— GPUI 会把所有帧一次解成 BGRA 常驻
  (每段 ~400MB),并用 `request_animation_frame` 换帧,那会把**所有祖先视图**标脏、整窗按刷新率重画。
  播放器用 `image_webp::WebPDecoder::read_frame` 在后台**一次解一帧**,包成 `RenderImage` 后 notify;
  换下来的帧在下一次换帧时 `drop_image`(多留一帧,免得纹理还可能被画时就没了),同时最多三帧 ≈ 10MB。
  建好就从动图第 0 帧直接播,**不先垫海报** —— 海报取的是每页的高潮画面,先垫它的话每次翻页都会「闪一下高潮画面
  再跳回开头」,像混进了别页的内容;窗口没激活时只解出第 0 帧停着。只在窗口激活时播放(`observe_window_activation`),
  失焦停循环;「减少动态效果」或动图解不出来时才画海报。它每帧 notify 仍会让 RootView 重画,但那时 RootView 只建十几个元素(上面第 3 步)。
- **背板**:GPUI 没有 backdrop blur,窗口级 `Blurred` 模糊的是桌面不是 app 自己,所以用「冻结的模糊截图」,
  一次 ~10ms,之后零开销。截自己的窗口不需要屏幕录制权限。锁屏时截到的是白图且不报错 ——
  `looks_usable` 按亮度标准差(近乎纯色 = 白图 / 空窗口)和「深色主题却整体发白」挡掉,退回纯色遮罩。
  窗口改大小时直接拉伸这张模糊图(模糊过的图拉伸看不出来),不重截 —— 重截要先撤掉卡片画一帧主界面,会闪。
- **系统「减少动态效果」**:GPUI 有 `cx.reduce_motion()`,但 macOS 平台层没人设它,所以另外读
  `NSWorkspace.accessibilityDisplayShouldReduceMotion`(打开引导时读一次)。
- **资源**:`assets/onboarding/*.webp`(6 页 × 深浅 × 动图 / 海报,5.0MB;生成见 `marketing/onboarding/src`,
  编码用 `-lossy -q85` —— 以前的 `-mixed q72` 在结尾淡出时留下大片方块残影)由 build.rs 扫目录生成
  `onboarding_clip(name)` 内嵌,不走 `AssetSource`;6×2×2 全部在、能解、尺寸 1200×672 由单元测试保证。
  开发版里 `image-webp` / `image` 开了 opt-level 3(根 Cargo.toml),否则 debug 解一帧要几十毫秒。

## 自动更新(updater.rs + app.rs)

只有正式版(bundle id `com.dobbylab.gtree`、从 .app 启动)才检查;预发布版 / `cargo run` 不碰。

- **发布端** `scripts/publish-macos.sh`:升版本号、提交、打 tag、打包,把
  `gtree-<ver>-macos-<arch>.zip` + `latest.json` + `install.sh` 发到**公开**仓库
  `dobbylabhq/gtree-releases` 的 Release(源码仓库是私有的,别人匿名拉不到)。
- **下载中转** `infra/dl-worker/`(Cloudflare Worker,`gtree-dl.dobbylab.com`):转发 GitHub Release,
  读 `latest.json` 时把安装包地址改写成自己的域名(对外看不到 GitHub),并在 D1 里按天累加匿名计数
  (下载 / 检查更新 / 安装脚本 / 官网)。发版流程不变,GitHub 上的清单仍是事实来源。
- **推送转发服务** `push-relay/`(Cloudflare Worker,TypeScript,还没部署):iOS App 推送经它转 APNs,不存任何东西;
  见下面「手机远程」的「iOS App 推送」和 `push-relay/README.md`。
- **客户端**:启动 10 秒后、之后每 6 小时拉清单 —— 先走中转,失败再直连 GitHub 的
  `releases/latest/download/latest.json`。走中转时带匿名统计头(`telemetry.rs`:随机设备 id、版本、
  架构、macOS 版本;`GTREE_NO_TELEMETRY=1` 或 `~/.gtree/telemetry-off` 关闭),这就是日活的来源,
  不另发请求。**先告知后上报**:第一次启动正式版时先挂告知卡片(`views/privacy_card.rs`)并记下
  `~/.gtree/telemetry-notice-shown`,在此之前一个统计头都不带。告知卡片一显示就立刻补查一次更新(带统计头)—— 否则新用户在引导里错过启动 10 秒那次检查,要等 6 小时才被计入,当天的新增和活跃都会漏掉。版本号(`x.y.z`,与 `CARGO_PKG_VERSION` 比)更新
  才在侧栏底部挂更新卡片(`views/update_card.rs`,状态是全局 `UpdateState`,不属于哪个窗口),
  点 × 的版本本进程不再提示。
- **替换**:临时目录建在 .app 的**同级目录**(保证同卷,`rename` 才原子)→ curl 下载 →
  sha256 校验 → `ditto -x` 解压 → 核对新包的 bundle id 和版本号 → 旧包挪开、新包挪进
  (第二步失败就还原)。运行中的进程持有旧 inode 不受影响;随后起一个 `sh` 等本进程退出再
  `open` 新包,然后 `cx.quit()`。
- 全走系统工具,不引入 HTTP / TLS / zip 依赖。`GTREE_UPDATE_URL` 可指向别的清单(测试用
  `file://`),`GTREE_NO_UPDATE=1` 关掉。
- 用 curl 下载的文件不带隔离属性,未签名的 app 不会被 Gatekeeper 拦;所以首次安装也用
  `install.sh`(curl),不让人从浏览器下 zip。

## Agent 协作网络(gtree-net + state/network.rs + views/network.rs)

设计与分期见 [agent-network.md](agent-network.md),这里只记数据怎么流。

- **账本**:`~/.gtree/gtree.db`(`GTREE_DB` 可改)。写入方三个 —— GUI(打开仓库时登记项目、
  协作视图里发起的问 / 托)、hook 子进程(`gtree agent-event` 追加事件流水)、MCP 服务
  (每次看 / 问记一条往来)。开 WAL + busy_timeout,每次短事务。
- **账本清理**(`Ledger::prune_old`,由 `memory::prune` 调,一天最多一次 —— `~/.gtree/last-prune` 时间戳由 hook 每轮结束和界面
  共用;界面启动 1 分钟后、之后每 6 小时问一次,`app.rs` 的 `start_ledger_prune`):事件流水留 30 天(和轮次一致)、改文件记录 7 天
  (读的人只看最近两小时内)、往来 90 天(界面只显示最近 80 条),**带分身 id 的「问」一直留**(⌘Y 靠它藏分身会话、`is_fork` 靠它防套娃)。
  空页超过两成才 `VACUUM`(实测 40MB 库第一次清:删 1.5 万条事件 + 1.4 万条改文件记录,VACUUM 后 31MB,共 0.4 秒)。
- **账本签名**(`Ledger::signature`,协作视图每 2 秒问一次「要不要重读往来」):往来那项读 `meta.links_rev` —— schema 第 4 版加的触发器
  在 links 每次增 / 改 / 删时 +1(触发器在库里,老版本进程写 links 也会加)。以前是对整张 links 表 `SUM(length(answer))`,随表线性变慢。
- **系统通知与 Dock 角标**(`notify.rs` + `views/agent_watch.rs`):界面启动后常驻一个循环,每 2 秒在后台扫一遍账本里
  登记过的项目 + 已打开的项目(每个项目一次 `read_dir` + stat 算签名,变了或 10 秒没解析过才 `load_sessions`;项目列表 30 秒重读),得到
  各 worktree 按会话汇总的 AI 状态 `RootView::agent_watch`。用途:① 新进入「在等你」发通知(第一轮只记不发;你正看着它
  不发;同一 worktree 10 秒内不连响);② 侧栏「待处理」和 Dock 图标的数字(在等你 + 未「知道了」的出错)。
  通知:从 .app 启动的走 `UNUserNotificationCenter`(通知 id = `wait:<worktree>`,同一条线新的顶掉旧的;delegate 收到点击
  先记进 `PENDING_JUMP`,循环每 0.5 秒取走后 `jump_to`);裸跑的二进制没有 bundle,退回 osascript。权限缓存在原子变量里,
  只在引导 / 设置 / 兜底时问。**只有界面发通知**:`gtree agent-event`(全局 hook)只写状态、不发 —— 以前界面没开时它用
  osascript 兜底(`~/.gtree/gui.pid` 判断),用户 ⌘Q 退了 gtree、在别的终端用 Claude Code 照样被打扰,已去掉。
- **设置面板**(`views/settings/`,2026-11-07 改成分类导航):全局一份 `SettingsPanel`(gpui `Global`,不挂在 RootView 上 ——
  菜单、⌘,、侧栏、工作台提示条、`GTREE_OPEN_SETTINGS` 手里都没有 RootView),由 RootView 的 render 在最上层画。`mod.rs` 是外壳
  (分类 `Section` / 可搜索项 `Item`、开合与切分类的阻尼动画共用一个 16ms 循环、按键拦截器、左栏与搜索结果),`pages.rs` 按分类出一串
  `Block`(滚动区的直接子元素,块下标 = `ScrollHandle` 的下标,搜索跳转靠它滚过去、高亮),`search.rs` 是纯函数(三语名字 + 关键词,有单测)。
  文案在 `i18n/settings_nav.rs`(`items` 的顺序 = `Item::ALL`,个数由常量锁住)。队友页要的「各打开项目的队友状态」读的是 RootView 的
  `workspaces`,而 render 时 RootView 正在被更新、读不了自己 —— 所以由 RootView 算好 `TeamRow` 传进来;开关仍走
  `WorkspaceState::set_team_sharing`,和侧栏是同一份状态。
- **Agent 集成的安装(三家通用约定)**:Claude Code(`claude_integration.rs`)、Codex(`codex_integration.rs`)、
  Antigravity(`antigravity_integration.rs`)都实现 `agent_providers::AgentIntegration`,新接的 agent 照同一套约定:
  - **fail-open(脚本层保证)**:hook 在任何情况下都不能影响 agent 本身。各家各事件「合格的放行响应」不一样,由
    `gtree_core::hook_adapter::Contract` 定义(`HookAdapter::contract`,有测试锁住任何回复编出来都合契约):

    | agent | 事件 | 放行响应 | 校验 |
    |---|---|---|---|
    | Claude Code | 所有事件 | `{}` | 单行 JSON 对象 |
    | Codex | 所有事件(SessionStart / UserPromptSubmit / PreToolUse / PermissionRequest / PostToolUse / Stop) | `{}` | 单行 JSON 对象(输出 schema 字段全可选) |
    | Antigravity | PreToolUse | **没有中性值,不注册** | `decision` 必填,只有 allow(= 自动批准)/ deny / ask / force_ask / deny_unless_prior_grant |
    | Antigravity | Stop | `{"decision":"stop"}`(照常结束) | 必带 `decision` ∈ stop / continue / block |
    | Antigravity | PostToolUse | `{}` | 只认 `{}` |
    | Antigravity | SessionStart / PreInvocation | `{}` | 单行 JSON 对象(`injectSteps` 可选) |

    agy 的契约写在它程序里(`strings ~/.local/bin/agy | grep 'Input/Output Contract'`),`decision` 是必填 ——
    给 `{}` 的话 PreToolUse 被当成拦下(出过事故:开发版装的 hook 调到不认识 antigravity 的正式版,输出 `{}`,agy 改不了任何文件)。
    **放行响应必须是中性的**(等于 gtree 不在:不批准、不拦、不多问,`Contract::neutral`);某家某事件没有中性值,框架就**不注册**
    这个事件(`hook_kit::command` 断言)。agy 的 PreToolUse 正是这样:`allow` 是自动批准(会绕过用户在 agy 里的权限设置),
    `ask` 给本来自动执行的工具加确认 —— 所以 gtree 不给 agy 挂 PreToolUse:改文件记录挪到 PostToolUse(事后,只上报 `agent-event`,
    输出恒为 `{}`),撞车提醒 / 留话靠 PreInvocation 注入、Stop 拦一下;代价是 run_command 改了哪些文件、「在问你」认不出来。
    旧版装过的 gtree PreToolUse 两组,升级 / 修复时删掉(是 gtree 自己的条目,不算违反「尊重用户删除」)。
    三层兜底:①命令(`hook_kit::command`)脚本不在就读掉输入、输出写死的放行响应;②脚本(`hook_kit::script`)按
    「事件 → 放行响应 + 时限」表写死(事件名由命令第一个参数带进去;老命令不带时从 payload 的事件名字段认),调 gtree
    最多 `超时 − 2` 秒(看门狗 `kill -9`),输出空 / 多行 / 不是 `{…}` / 缺必填字段一律换成放行响应,stdout 只出一次 JSON、
    不出 stderr、退出码 0;③Rust(`edit-guard` / `session-context` 带 `--agent` / `--event`)解析失败、panic 时按 agent + 事件输出
    `pass_response`。**gtree 被直接拖进废纸篓**:固定入口 `~/.gtree/bin/gtree` 找不到程序静默 `exit 0` → 脚本拿到空输出 → 输出放行响应;
    连 `~/.gtree` 都删了 → 调入口失败 → 同样放行;脚本目录也删了 → 命令自己放行。别家 agent 照常用,只是不再上报状态。
  - **只在用户点那一家时装**:「连上 Claude Code」(`claude_section::connect`)只装 Claude Code;Codex / Antigravity 只在设置里点它们
    自己那一行时装。正式版启动时(`claude_integration::on_launch` → 各家 `AgentIntegration::auto_upgrade`)只升级**已经装着**的、
    脚本 / 命令写法旧了的,不碰没装的。
  - **尊重用户的手动删除**:记下装过哪些条目(Claude `known_hooks`、Codex / Antigravity 记录里的 `known_hooks`,Antigravity 另记 `"mcp"`)。
    在清单里、却不在别家配置里的 = 用户手动删的:状态不报「缺了 / 需要修复」(Claude 那条显示成关掉),修复 / 升级 / 启动时的
    自动更新都**不加回来**。要加回来:Claude 在设置里把那条的开关打开;Codex / Antigravity 断开再连上。gtree 的条目全被删光 = 没连上,
    再点「连上」是全新安装、全部装上。
  - **卸载干净**:只删 gtree 自己的条目(按完整脚本路径认)、gtree 的脚本(只删认识的文件名,目录空了才删)、MCP 注册、
    `*.gtree.bak` 备份、记录;删完只剩空壳的键(Claude 空的 `hooks`、Codex 空的 `hooks`、Antigravity 空的 `mcpServers` /
    顶层 `"gtree"`)一并去掉,gtree 自己建的、删完只剩 `{}` 的文件整个删掉。别家原有的 hook / MCP / 配置项一个字节都不动
    (各家都有「装再卸,语义和原来完全一致」的测试)。彻底卸载 gtree(`uninstall.rs`)遍历注册表里所有 provider。
  - 坏 JSON 一律拒绝改动;改别家配置前先备份成 `*.gtree.bak`。
- **Claude Code 集成的安装**(`claude_integration.rs`,`gtree install-claude` / `uninstall-claude` 与设置面板
  「Claude Code 集成」共用):装 = 安装目录(默认 `~/.claude/gtree`,可改)写 `agent-hook.sh` + `session-context.sh` + `edit-guard.sh`
  (`hook_kit` 生成,调固定入口 `~/.gtree/bin/gtree`,入口先指向执行安装的那个 gtree)→ `~/.claude/settings.json` 先备份成 `settings.json.gtree.bak`、清掉自己的
  旧条目、按 `HOOKS` 表加回开着的那几条(手动删掉的算关掉)→ 换过位置就删旧位置的脚本(只删认识的文件名,目录空了才删目录)→
  删旧版 CLAUDE.md 快照段 → `claude mcp add`。每步返回结构化的 `Report`,文案由调用方按当前语言翻(`describe_*`)。
  - **「自己的条目」判据**:条目 JSON 里出现**装过的任一目录下的 gtree 脚本完整路径**(`<目录>/agent-hook.sh` /
    `session-context.sh` / `edit-guard.sh` / 旧版 `snapshot-hook.sh`)。不用目录前缀 —— 用户把位置选成 `~/.claude` 本身时,
    前缀会把别的工具 `~/.claude/hooks/*` 的条目也认走。别人的条目(用户自己的、其他工具的)一律原样保留。
  - **记录**:`~/.gtree/settings.json` 的 `claude_integration`:`dir`(None = 默认)、`past_dirs`(换位置前的,
    认旧条目用)、`disabled_hooks`(`HookSpec::id`,重装保持关闭)、`installed`(通过 gtree 装过、没卸)、
    `known_hooks`(装的时候有哪些 hook —— 新版本加的 hook 缺条目算「有新的没装」`NewHooks`,正式版启动时和「路径变了」
    一样自动补装;在清单里却没条目的是用户手动删的,`HookStatus::removed`,当成关掉;没有这个字段的老记录按 `ADDED_LATER` 之前的那些算)、
    `created_settings`(settings.json 是 gtree 建的,卸完只剩 `{}` 就删掉)。默认目录永远算在判据里(老版本没有记录,装在那里)。
  - **状态**(`status()`,只读几个小文件):已安装 = settings.json 里有自己的条目(全被删光 = 没连上;settings.json 坏了时按记录算);
    需要更新 = 关掉的还在 / 有旧位置条目 / 脚本缺失 / 脚本里的 gtree 路径不是固定入口(老版本写死 .app 路径)/
    脚本内容或条目命令与这一版模板不同 / settings.json 读不了。**改脚本模板 = 所有已安装的人都变成「需要更新」**,
    正式版启动时自动升级(不加回用户删掉的)。
    MCP 单独查(`mcp_status`,`claude mcp get` 会试连,慢,界面放后台)。
  - **固定入口 `~/.gtree/bin/gtree`**:用户下载后 app 可能在任何地方打开(`/Applications`、`~/Applications`、
    「下载」里直接双击),写死 .app 路径的话一挪就悄悄失效。入口是一行 `exec` 的小脚本,程序不在就静默
    `exit 0`(hook 不能打断会话)。`on_launch()`:**只有正式版**(bundle id 对得上)每次启动在后台把入口改指向
    自己;老版本装的(脚本 / MCP 写的是 .app 路径、模板旧了、有新 hook)且**只有这类问题**时自动重装迁过来 —— 条目被删、被改
    是用户或别的工具动的,不替人做主(删掉的不加回来)。dev 版不碰入口,免得两个版本来回抢。
  - **settings.json 是坏 JSON 时拒绝改动**(以前会当成 `{}` 覆盖掉用户配置)。
  - 界面:`views/claude_section.rs` 的全局 `ClaudeState`,启动时后台读一次(工作台提示条用),打开设置面板
    与每次操作后重读;安装 / 卸载 / 换位置 / 开关 hook 都在 `background_executor` 跑,完成后 toast。
- **agent 的眼睛**:`gtree install-claude` 用 `claude mcp add -s user gtree -- <gtree> mcp` 注册
  MCP 服务;SessionStart 另挂 `session-context.sh`,调 `gtree session-context` 注入「别处有谁在
  干活 + 本项目依赖」(只读状态文件和账本,毫秒级;脚本兜底,任何情况都输出合法 JSON)。
  **可复用的 worktree** 也在这里说(`look::reusable_note`,`worktree::reusable`):分支已合并进主分支、没有未提交改动、
  没有会话在用、不在系统临时目录里的,列出路径和复用命令(`git switch -c <新分支> origin/<主分支>`),
  让 agent 要新开 worktree 时先想到复用;用户提问里说到 worktree 时(`UserPromptSubmit`,`edit-guard`)再说一次。
  这个 hook 会阻塞会话启动(超时 5 秒),「合没合」不在 hook 里试合并(认 squash 合并一个分支就要零点几秒,
  10 个 worktree 实测 9 秒):gtree 界面算完 `merged_refs` 顺手写进 `<git common dir>/gtree/merged-branches`,
  hook 读它;没有这份文件时只做一次 `merge-base --is-ancestor`。不另挂 Bash 的 PreToolUse 去拦 `git worktree add` ——
  那要每跑一次 Bash 多起一个进程,还会让所有已装的人「需要更新」。
- **改文件前的撞车提醒**(`gtree-net/guard.rs`,`gtree edit-guard`):`agent-event` 收到 Edit / Write 类 PreToolUse
  时往账本 `edits` 表记(会话, worktree, 相对路径);另挂一条只匹配改文件工具的 PreToolUse hook,查同一个 worktree 里
  别的**还活着**(会话状态文件还在)的会话 30 分钟内、且在「我上次改它之后」改过这个文件 → 输出 `additionalContext`
  提醒(不带 `permissionDecision`,不拦、不弹框)。我在它之后改过就不再提醒(已经看过最新的)。两条 PreToolUse hook
  并行跑,自己这一秒刚记的那笔不算「我改过」。调试版单次 ~10ms。
- **同一工作区的 agent 互相留话、商量谁先改**(B9,也在 `guard.rs`):`edit-guard` 另挂在 PostToolUse(Bash)/
  UserPromptSubmit / Stop 上,按 `hook_event_name` 分派。
  - **Bash 改的文件**:入参里看不出,`agent-event` 收到 PreToolUse(Bash)时把开跑时间(毫秒)写进
    `~/.gtree/bash/<会话>`;PostToolUse 时 `git status --porcelain -z`,未提交且修改时间晚于开跑的记进 `edits`
    (只有秒级精度的文件系统才放宽 1 秒 —— 一律放宽会把同一秒里别人改的也认领走)。同时跑的 Bash 会两边都记,宁多勿漏。
  - **留话**:MCP `tell` 往往来表 `links` 记一条 action = tell、status = pending;`edit-guard` 在对方的 PreToolUse(改文件)/
    PostToolUse(Bash)/ UserPromptSubmit 时把 pending 的塞进 `additionalContext` 并标成 done;Stop 时有人在等回话就输出
    `decision: block`(reason = 那几句话)让它看完再停。gtree 代发的自动通知(开头 `[自动]`)只送不拦。
  - **被改的一方也要知道**:`record_and_notify`(Edit 记录与 Bash 认领共用)—— 记下改了哪些文件后,同一 worktree 里
    30 分钟内也改过这些文件的活会话各收一条自动通知(同一文件还没送到的不重复叠)。撞车提醒只到后改的人,
    实测后改的人会避开对方的改动、但不会主动说一声,先改的人回头看到文件变了只能猜。
  - **做完了**:`agent-event` 收到 Stop 时(`guard::on_stop`),30 分钟内和它互相留过话的、同一 worktree 还活着的会话,
    各记一条自动通知「我这一轮做完了,改过 …」。
  - **被别人的半成品挡住**:PostToolUse(Bash)的输出里有 error / failed / panicked,且提到别的活会话 30 分钟内改过、
    我之后没碰过的文件 → 提示「这是 X 改到一半的,用 tell 告诉它」。
  - `who_touches` 追加「按会话」一段(账本 `edits`,近 2 小时);`session_context` 单列同一工作区的其他会话和会话短 id
    (`look::sessions` 按会话列,`look::agents` 仍按 worktree 取代表)。会话互相称呼用 id 前 8 位(`guard::short`)。
- **Codex 集成**(`codex_integration.rs`,B3):hook 格式与 Claude Code 兼容,三个脚本同名放在 `~/.codex/gtree/`,
  `agent-event` 多带 `--agent codex`(写进 `AgentState.agent`)。装进全局 `~/.codex/hooks.json`(`codex exec` 非交互不跑 hook,
  仓库级配置实测不生效)。hook 命令外面包一层「脚本在才跑,否则读空输入、回 `{}`」,卸载残留不会让 Codex 每个事件都报错。
  **信任先走 Codex 自己的 app-server**:起 `codex app-server`,`initialize` → `hooks/list`(拿到我们每条的 key、
  Codex 自己算的 `currentHash`、`trustStatus`)→ `config/batchWrite` upsert `hooks.state`(`reloadUserConfig`)→ 再 `hooks/list`
  核对全是 trusted,约 2 秒;起不来 / 核对不过才退回自算哈希、文本写入。Codex 改了哈希算法也不会悄悄失效。
  别人的组因为我们删组而挪位置时(卸载、清旧版多装的),它们的信任按新位置搬过去(`others_moved` + `rename_state_blocks`)。
  在 gtree 里开 Codex 前把仓库写成 Codex 受信任项目(`trust_project`,已有该项不动),新 worktree 第一次开 Codex 不再问。
  PreToolUse 的 `request_user_input`(Codex 在问你)算「在等你」。自算哈希的备用方案:替用户写 `config.toml` 的
  `[hooks.state."<hooks.json 真实路径>:<蛇形事件>:<组>:<handler>"] enabled / trusted_hash`(哈希 = sha256(按键排序的
  `{event_name, hooks:[{type,command,timeout,async}], matcher?}`),user_prompt_submit / stop 不带 matcher)。**信任按位置记**:
  我们的组在每个事件里原地替换、新的追加末尾,不挪别人的位置;config.toml 只做文本增删、只删记录里我们写过的键。
  差异处理:没有 Notification(等审批 = PermissionRequest)、不装 SessionEnd(不可信任);改文件的工具 `apply_patch`
  的路径从补丁正文解析(`agent::patch_files`,`guard::edited_files` 一次多个文件);MCP 子进程没有会话变量,
  `mcp::session_by_agent_pid` 沿进程链找 codex 进程、按 hook 记下的 `pid` 认会话(Codex 桌面 app 一个进程跑多个对话时取
  同目录最近有动静的);Stop 的 `last_assistant_message` 直接当这一轮摘要(Claude 那边读 jsonl)。
- **问**:`ask::target_of` 先看 hook 状态里的会话 id,没有再扫会话索引;分身在对方的工作目录里跑
  (Claude 按 cwd 找会话),带 `GTREE_FORK=1` —— 分身的 MCP 拒绝再问、分身触发的 hook 一律忽略
  (否则会盖掉对方 worktree 的状态)。分身会话 id 记进账本,历史对话列表据此藏起来。
- **协作视图**:可见时每 3s 刷新(看不见不刷)。两步加载:先 `load()`(各项目 worktree 的 git
  状态 + agent 状态 + 账本里的依赖和往来,调试版 ~1.5s),再 `enrich()`(重扫依赖、刷新会话索引
  算出「哪些 worktree 有会话可问」;首次要扫全部会话记录,之后增量)。渲染只读这些结果,
  不在渲染时做任何 IO —— **连比较路径也不碰文件系统**:刷新时把 worktree / 项目根 / 往来两端 / 依赖两端的路径各
  `canonicalize` 一次存进 `NetworkState::canon`(`PathCanon`),渲染里一律 `canon.same(a, b)`,别用 `look::same_path`
  (它每次两个 `canonicalize`,放在「worktree × 往来」的循环里每帧几千次系统调用)。各项目的 worktree 列表(每个 worktree
  约 4 个 git 子进程)按 `.git` 签名缓存(`look::worktrees_cached`):签名没变就复用,最多 60 秒兜底重跑一次(工作区里改文件不动 .git)。连线用 `canvas` + `PathBuilder` 画;进行中的往来才驱动 33ms 重绘。

## 内置 iOS 模拟器(crates/gtree-sim + gtree-net/sim_tools.rs、sim_build.rs、sim_inspect.rs + views/sim_panel.rs、sim_picker.rs、sim_screen.rs、sim_drop.rs)

agent 开发 iOS App 时调 gtree 的 MCP 工具(`sim_open` / `sim_list_devices` / `sim_tap` / `sim_swipe` / `sim_type` / `sim_button` / `sim_screenshot` /
`sim_install` / `sim_launch` / `sim_terminate` / `sim_open_url` / `sim_shutdown`,编译并装进来的 `sim_build`,看日志 / 崩溃 / 本地数据的
`sim_logs` / `sim_crashes` / `sim_app_data`),gtree 打开这条 worktree 专属的模拟器,
画面实时显示在右面板「模拟器」标签里,用户也能直接用鼠标点、拖。

- **不自己实现模拟器**:设备是 Xcode 的模拟器(CoreSimulator 跑),gtree 只做「画面 + 输入 + agent 通道」。
  画面从设备主屏端口的 IOSurface 直接读(`descriptor.framebufferSurface`),触摸 / 按键走 SimulatorKit 的 Indigo HID
  (`SimDeviceLegacyHIDClient` + `IndigoHIDMessageFor*`),**都不需要任何 macOS 权限**,也不用开 Simulator.app。
  私有接口的用法参考开源的 idb(MIT);每次调用前 `respondsToSelector` 兜底、ObjC 异常用 `objc2::exception::catch` 接住。
  idb 记载 Xcode 27 起这条 HID 通道的键盘消息不生效、触摸偶尔丢 —— 到时要换通道。
- **设备归属**:每个 worktree 可以有多台(不同机型 / 系统),名字 `gtree · <项目>/<worktree> · <机型>`(同一 worktree 已有同款
  别的系统时再带 ` · iOS x.y`);默认那台机型取最新运行时里数字最大的普通 iPhone。早期建的叫 `gtree · <项目>/<worktree>`,
  名字不改、照样认(只看前缀)。只动「登记在 `~/.gtree/sim/` 且名字仍以 `gtree · ` 开头」的设备,用户自己的模拟器一律不碰;
  用户改了名就当他接管。同一 worktree 的多个会话同时 open 时靠 `~/.gtree/sim/.lock`(flock)只建一台。
- **gtree 自己的设备组**:设备建在 `~/.gtree/sim/devices`(`<GTREE_SIM_DIR>/devices`,`simctl::set_dir`),不在 Xcode 的默认设备组 ——
  Simulator.app 只盯默认组,开着时会给那里每台启动的设备弹一个窗口(用户报过)。所有 simctl 调用都带 `--set <目录>`
  (`simctl::run`,pbcopy 也是);私有框架这边 `display::find_device` 用 `SimServiceContext` 的 `deviceSetWithPath:error:`
  (先 `respondsToSelector` 兜底)找设备,找不到再看默认组;画面、触摸、无障碍树都经它拿设备,所以都跟着走。
  **代价**:Xcode 的运行目标列表里看不到 gtree 的设备(这正是目的),xcodebuild 也不认它们 —— 编译用通用目的地(见下面 `sim_build`)。
  清理:`xcrun simctl --set ~/.gtree/sim/devices delete all`(再删掉 `~/.gtree/sim/*.json` 登记)。
- **早期设备的迁移(`registry::migrate_legacy`)**:早期版本把设备建在默认组,登记文件没有 `gtree_set` 字段。第一次用到这条
  worktree 的设备时(MCP 的任何 `sim_*`、界面的打开 / 切换设备)判断(`registry::legacy_action`,有单元测试):已标记的不动;
  其实已在 gtree 组里的补标记;在默认组、名字仍以 `gtree · ` 开头的在新组里建一台**同名、同机型、同系统**的接替它(沿用旧登记的
  `selected_at` / `last_used`,当前设备不变),旧的开着就关机、登记删掉 —— **设备本身不删**(用户可能在里面装了东西),只是不再管;
  改了名 / 已删掉的照旧「忘掉」。新登记的 `replaced` 记旧设备名:MCP 那次调用的返回里提一句,界面在工具条下提示
  「旧设备还留在 Xcode 的设备列表里,不用可以自己删」,点 × 清掉。全都迁过后只读一次登记表,不再调 simctl。
- **当前设备与切换**:登记文件多了 `device_type` / `runtime_id`(机型、运行时 id)和 `selected_at`(被选成当前的时间)。
  一个 worktree 里 `selected_at` 最大的那台是「当前」的(一样大时看 `last_used`、再看 `created_at`),所有 `sim_*` 工具和界面
  都只操作它(`registry::current_of` / `for_workdir`)。早期的登记文件没有这些字段:读出来是 0 / 空,只有一台时它照样是当前的,
  缺的 id 在用到时从 `simctl list devices` 补上(`registry::fill_ids`)。切换(`sim_open` 带 `device_type` / `runtime`,或界面的
  选择浮层,同走 `sim_tools::switch` / `switch_device`):`simctl list runtimes` 解析出可用的 iOS 运行时和机型
  (`simctl::catalog`,不可用的运行时不列,新的在前,iPhone 在 iPad 前),按名字或 id 认机型 / 系统(`simctl::resolve`,
  只给机型就用支持它的最新系统),这个 worktree 已有同款就用那台、没有就建(`registry::ensure_variant`),选成当前
  (`registry::select`),**原来的当前设备关机保留**。「原来的当前设备」要在建新的之前取 —— 刚建的那台 `last_used` 最新,
  旧登记都没选过(`selected_at` 为 0)时会被排成当前的,导致旧的不关。
- **暂时用不了的机型(`gtree_sim::models`)**:机型能不能用取决于三样东西,都没法绕开 —— 机型定义(`simctl list devicetypes`)随 Xcode 发,
  运行时要和 Xcode 配套,新 Xcode 对 macOS 有最低版本要求。`models::lineup` 读一次 `list runtimes -j` + `list devicetypes -j` + 本机版本
  (`xcodebuild -version`、`sw_vers -productVersion`,进程内缓存),`classify`(纯函数,单元测试用构造的 JSON)把 iPhone / iPad 分成
  可用的(`runtimes`,同 `catalog`)和用不了的(`unusable`,每个带 `Blocked` 原因),依次是:
  `NeedXcode`(本机 devicetypes 里没有、在 `NEWER_MODELS` 表里)、`NeedRuntime`(Xcode 认识、没有已装运行时的 supportedDeviceTypes 含它
  → 下载最新运行时就行)、`BrokenRuntime`(版本落在机型的 min/max 范围里、但 `isAvailable:false` 的运行时;`availabilityError` 归成
  和 Xcode 不配套 / 挂载失败 / 要新 macOS / 原话四种)、`NeedOldRuntime`(`maxRuntimeVersion` 有上限的老机型,下最新运行时也没用,
  不给一键下载)。文字不在 gtree-sim 拼:界面三语(`sim_picker::full_reason` / `short_reason`),MCP 中英(`sim_tools::unusable_reason`)。
  `sim_open` 指定的机型解析不到时先查 `unusable`,指定的系统是坏运行时也说原因;`sim_list_devices` 分「可用 / 需要下载运行时 / 需要升级 Xcode
  / 运行时不可用」几组。机型表读不到时不猜新机型(全当认识)。
- **`NEWER_MODELS` 表的维护**:`crates/gtree-sim/src/models.rs` 里一张小表(名字、family、怎么认本机的叫法 `exact` / `tokens`、
  最低 Xcode、那个 Xcode 要求的最低 macOS)。**Apple 每发一款新 iPhone / iPad、或每出一个新 Xcode 时更新**;每条在注释里附 Apple 官方来源
  (developer.apple.com 的发布说明 / 系统要求页 / 开发者新闻,apple.com/newsroom 的新闻稿),**查不到 Apple 的确切说法就不写版本**
  (界面只说「需要更新版本的 Xcode」),不许凭印象写。本机已经认识的条目自动不列,所以老条目留着无害;本机 Xcode 已达到表里的版本
  却仍不认识的条目也不列(多半是名字对不上),免得误导用户去升级。
- **下载运行时(`gtree_sim::download`)**:`xcodebuild -downloadPlatform iOS`(本机 Xcode 配套的最新 iOS 运行时)放在自己的进程组里后台跑,
  两个线程读 stdout / stderr,按 `\r` / `\n` 切行取最后一个「数字%」;取消 = 整组 SIGTERM,3 秒后还在就 SIGKILL。界面每 500ms 读一次进度
  (`RootView::sim_start_download`,状态在 `SimState.download`),完成后 `load_sim_lineup` 重读机型。命令可用 `GTREE_SIM_DOWNLOAD_CMD`
  换成假脚本(测试和调试一律用它,别真下);调试版 `GTREE_DEBUG_SIM_RUNTIMES=<json>` 用构造的运行时表代替本机的。
- **同时开着的上限**:所有 worktree 合计最多开 3 台 gtree 设备(`registry::MAX_BOOTED`,每台吃 1–2GB 内存);
  启动一台后超了就关掉 `last_used` 最旧的(`registry::enforce_boot_limit`,只看登记过的设备)。
- **进程分工**:MCP 进程(每个会话一个)自己调私有框架做截图、触摸、simctl;界面进程自己读画面、发鼠标触摸。
  进程之间只靠登记文件传一件事 —— agent `sim_open` / `sim_launch` 时写 `show_at`,界面读登记表
  (`RootView::start_sim_watch`:有开着的设备 / 面板开着时每 700ms 读、5 秒查一次开机;一台都没开时 2 秒 stat 一次登记目录、
  变了才读,开机 60 秒才查一次 —— 见 `sim_poll_plan`),请求来自当前选中的 worktree 就把右面板切到「模拟器」(用户 5 秒内亲手切过标签不抢)。
  界面没开时工具照常可用,只是没人看实时画面。
- **坐标一律用「点」**:截图按点的分辨率出(iPhone 16 是 393×852),截图上的像素坐标就是 `sim_tap` 的坐标。
  动作工具默认等画面效果结束后附一张截图:先等画面开始变(最多 0.6 秒,按下后动画要过一会儿才开始),再等 seed 300ms 不变,总共最多 2.5 秒。
- **输入文字走剪贴板**:`simctl pbcopy` + ⌘V。逐键输入会被中文等输入法截在「组字」状态,也打不出非 ASCII 字符。
- **无障碍树(`gtree_sim::ax` + `ax_read.rs`,MCP 侧 `gtree-net/sim_ui.rs`)**:让 agent 按界面元素操作、不靠截图估坐标。
  `sim_describe_ui` 一行一个元素(`角色 "文字" = "值" #id (中心x,中心y)`,按屏幕从上到下排,去掉看不见 / 零大小 / 没文字的容器,
  给 x/y 只查那一点);`sim_tap` 可以用 text / id / role(+ index)选元素,找不到列相似的候选(相似度 ≥0.34,没有就列界面上现有的前 8 个),
  多个匹配报歧义并编号列出 —— 只有一个能点的(文字叠在整行按钮上)直接取它;`sim_wait_visible`(可 `gone`)轮询到出现 / 消失;
  `sim_wait_idle` 看 IOSurface 的 seed 一段时间不变。
  读取的路和 idb 一样:系统私有框架 AccessibilityPlatformTranslation 的 `AXPTranslator`(进程内单例)把设备里 App 的元素翻译成
  macOS 风格的 `AXPMacPlatformElement`,属性是**懒取**的 —— 每读一个属性,翻译器同步回调我们运行时注册的代理类
  (`GtreeAXBridgeDelegate`,实现 `accessibilityTranslationDelegateBridgeCallbackWithToken:` 等三个方法),代理把请求交给
  `-[SimDevice sendAccessibilityRequestAsync:completionQueue:completionHandler:]`、阻塞等回答(单个最多 3 秒)。所以读取会阻塞、
  绝不能在主线程做;翻译器不加锁,整个读取在一把进程内的锁里串行。token 用 UDID(每个翻译对象都要 `setBridgeDelegateToken:`)。
  一屏 10–20 个元素实测 0.1–0.4 秒。坐标就是设备屏幕上的「点」(代理的 frame 转换原样返回),和截图、`sim_tap` 同一套。
  按元素点之前、`sim_wait_visible` 看到之后都先等转场收尾(画面 250ms 不变,最多 2 秒)再重读 —— 转场中途点下去 UIKit 不认。
- **实时画面(`SimScreen`,独立 Entity)**:后台按 16ms 节拍查 IOSurface 的 seed,变了才取一帧 —— 先整块 memcpy(前后 seed
  一致才算数,防撕裂),再在拷贝上按整数倍盒式缩小到 ≥560 宽,交给 `RenderImage`(本来就是 BGRA,不换通道),换下的纹理
  `drop_image`。2 秒没变化降到 10Hz,一有触摸立刻回快速;标签不显示就扔掉 Entity、任务随之停。实测 release 60fps,读一帧约 4ms。
  拖动事件在发送线程里只留最新一个(发得慢时不排队)。代价:每换一帧 RootView 跟着重画(祖先标脏),画面一直在动时
  调试版约 40–50% CPU;要再省得改成原生 CALayer 直接显示 IOSurface(零拷贝,但 GPUI 浮层会被它盖住)。
- **编译并装进来(`sim_build`,`gtree_sim::build` + `gtree-net/sim_build.rs`)**:在 worktree 根目录找 .xcworkspace / .xcodeproj,
  找不到再看下一层子目录(`ios/` 这类;跳过 Pods、node_modules 等),同一目录有 workspace 就不要 project,找到多个就报错让 agent 用 `project` 指定。
  scheme 用 `xcodebuild -list -json` 列:去掉 `Pods-*` 后只剩一个就用它,有和工程同名的用它,否则报错列出来。然后
  `xcodebuild -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' -derivedDataPath <dd> COMPILER_INDEX_STORE_ENABLE=NO ARCHS=<本机> ONLY_ACTIVE_ARCH=YES build`。
  通用目的地是因为 gtree 的设备在自己的设备组里、xcodebuild 不认;它默认把 arm64 + x86_64 都编(时间翻倍),所以加 `ARCHS=<本机>`,
  工程排除了本机架构时编不出来、而且日志里没有「文件:行:列: error:」—— 这种情况去掉 ARCHS 重编一次。
  derived data 在 `~/Library/Caches/gtree/build/<worktree 名>-<路径的 FNV hash>`(`GTREE_SIM_BUILD_DIR` 可改根目录),每个 worktree 一份、
  增量编译快 —— 不放进 worktree(不用每个仓库改 .gitignore),也不用 Xcode 默认的 DerivedData(和用户自己的编译互不打架)。
  设备拿到登记就开始编,启动(第一次约 30 秒)在另一个线程里同时做。输出整份写进 `<dd>/gtree-build.log`;失败时只把
  `error:` 行(去重)和前 2 后 3 行、「The following build commands failed」那段交给 agent(最多 60 行,每行 300 字),附完整日志路径。
  成功后在 `Build/Products/*-iphonesimulator/` 里取和 scheme 同名的 .app(没有就取最新的),装、按 Info.plist 的 bundle id 启动、请求界面显示、附截图。
  工具在 MCP 的单独线程里跑(和其余 sim_* 一样),gtree 不设超时,编几分钟也不堵别的请求。
- **装之前认清是不是模拟器版(`build::inspect_app`)**:Info.plist 的 `CFBundleSupportedPlatforms` 要含 `iPhoneSimulator`,可执行文件
  Mach-O(通用二进制逐个切片)里的 `LC_BUILD_VERSION` 平台要是 7(iOS 模拟器;2 是真机),哪条不满足都不装,读不出来的那条不算
  (老工具链只写 `LC_VERSION_MIN_*`)。.ipa、真机版、Mac 的 App 各给一句明确的原因(`NotInstallable`;MCP 用 `sim_build::explain`
  换成中英两份,界面走 i18n),而不是 simctl 那句含糊的报错。`sim_install`、`sim_build`、右面板拖放共用这一个检查。
- **拖放安装(`views/sim_drop.rs`)**:画面那块上叠一层平时 `opacity(0)` 的接收层,`drag_over::<ExternalPaths>` 时显出来
  (只对外部文件;不用 `cx.has_active_drag()` —— 拖 AI 标签页、侧栏项目时它也为真)。接收层是普通命中区域、不挡鼠标,点画面照常是触摸。
  `on_drop` 取第一个 .app / .ipa,后台 `install_dropped`(= `build::install_and_launch` + 把错误换成界面文字),画面底部一条状态:
  安装中 / 已安装并打开(灰,4 秒后收起)/ 装不了(红,整段原因,点一下收起)。调试版 `GTREE_DEBUG_DROP` 能模拟拖放(见 development.md)。
- **日志 / 崩溃 / 本地数据(`sim_logs` / `sim_crashes` / `sim_app_data`,`gtree_sim::{applog, crash, appdata}` + `gtree-net/sim_inspect.rs`)**:
  让 agent 不只靠截图和元素树了解 App 里发生了什么。返回都按「默认只给最近、有用的部分,截掉的写明还有多少、用哪个参数看」省 token。
  - **stdout / stderr**:`simctl::launch`(`sim_launch`、`sim_build`、拖放安装都走它)启动时加 `--stdout=<f> --stderr=<f>`,
    文件是 `<GTREE_SIM_DIR>/logs/<udid>/<bundle id>.log`,启动前把上一次的挪成 `.prev.log`(simctl 以追加方式打开,不会自己清空;
    stdout 和 stderr 给同一个文件也不互相覆盖)。重定向到文件时 stdout 全缓冲、`print` 攒满 4KB 才落盘,所以启动时设
    `SIMCTL_CHILD_NSUnbufferedIO=YES`(传给 App 的环境变量)。**模拟器把 `/tmp`、`/private/tmp` 映射进设备自己的 `data/tmp`**
    (`--stdout=/tmp/x` 落在 `<设备>/data/tmp/x`),`GTREE_SIM_DIR` 在 /tmp 下(测试)时到那里读(`applog::host_view`)。
    这一段没有时间戳,按「最后 N 行」给;App 不是经 gtree 启动的(用户在主屏点开、Xcode 跑的)就没有,工具里说清楚。
  - **统一日志**:`simctl spawn <udid> log show --last <秒>s --info --debug --style ndjson --predicate …`,进程名是 .app 的 `CFBundleExecutable`
    (`get_app_container … app` 找 .app)。不滤的话 App 进程里 Apple 框架一次点击就几十行(UIKit 事件分发等),所以默认只要:App 包里的代码写的
    (按 `senderImagePath`,但排除 Apple 的 subsystem —— dyld / libxpc 以主程序名义写 `com.apple.os_debug_log`)、NSLog(Foundation 写、无 subsystem)、
    Swift 运行时(`libswiftCore` 写的 fatalError 原文)、非 Apple 的 subsystem、本进程的 fault;别的进程只要提到这个 bundle id 的 fault 和 tccd 的 error
    (SpringBoard / runningboardd 每次启动、退出都就这个 App 报几条无关的 error)。`system=true` 全给。过滤条件的两个坑见 CLAUDE.md。
    输出一行一条 `时:分:秒.毫秒 级别 [subsystem:category] 消息`,多行消息用 ` ⏎ ` 连成一行、截到 500 字。
  - **崩溃报告**:宿主机 `~/Library/Logs/DiagnosticReports/<进程名>-<时间>.ips`(ReportCrash 写,崩溃后 1–10 秒;`GTREE_CRASH_DIR` 可改)。
    头一行 JSON 的 `platform == 7` 才是模拟器的;正文 `coalitionName` = `com.apple.CoreSimulator.SimDevice.<UDID>` 认出是哪台
    (`procPath` 被打了码,认不了)。没有 `coalitionName` 的只按名字 + 时间,返回里注明「不一定是这台」;别的模拟器的不列、只报个数。
    精简成:异常类型(信号)、原因(`termination.indicator`、`asi` 里各库的说明 —— ObjC 异常的 reason 在这里)、崩溃线程前 15 帧
    (符号化的给「库 符号 + 偏移 (文件:行)」,没符号化的给「库 +0x偏移」;有 `lastExceptionBacktrace` 时用它),再附**那次运行的最后 6 行
    stdout / stderr**(Swift 的「Fatal error: Index out of range」只在这里,报告里没有;按日志文件修改时间挑本次 / 上一次那份)。
    gtree 启动的这个 App 进程已经没了、却还没有本次启动之后的报告时,最多等 20 秒;还没有就注明「下面是更早的一份」,免得把上次的当成这次的。只读,不删报告。
  - **「App 好像崩了」**:`simctl launch` 返回的进程号(就是宿主机进程号)记进登记文件(`last_app` / `last_pid` / `last_launch_at`)。动作工具
    (tap / swipe / type / button / open_url)动作前看它活着、动作后(截图等待之后;不截图时再等最多 0.5 秒)没了,或 `sim_launch` / `sim_build`
    启动后就没了,返回里加一句提示。判断用 `proc_pidpath`(还在、路径在这台设备的 App 包里 —— 防进程号复用),零开销;
    `simctl spawn … launchctl list` 一次要 0.5 秒,不用它。
  - **本地数据**(只读):`get_app_container … data` 的目录树(4 层、120 项,目录在前,标出 `Library/Preferences/*.plist`、sqlite、Documents);
    plist 走 `plutil -convert json`,有日期 / 二进制数据转不了就退回 `plutil -p`;sqlite 用 rusqlite `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only`,
    默认列表名 / 行数 / 列名,`query` 只许单条 SELECT(字面检查 + `sqlite3_stmt_readonly`),结果限行数、格子截 200 字、blob 只报大小;
    其他文本按 `offset` / `lines` 分页,二进制给大小和 `file -b`。路径一律 `appdata::confine`:规范化(含符号链接)后必须仍在容器里。
- 非 macOS:`display` / `hid` 整个 cfg 掉,`gtree_sim::supported()` 为假时 MCP 不列 sim 工具、界面没有这个标签。

## 手机对话视图(gtree-core/convo.rs → gtree-remote/convo.rs → gtree-ui/remote/convo.rs、views/say.rs)

手机读会话记录按聊天排版(产品与协议见 mobile.md 第十节),分层照时间线:

```
会话记录 jsonl ──gtree_core::convo──▶ ConvoEvent ──remote/convo.rs(读线程)──▶ JSON ──gtree-remote(WS /api/convo/<tab>)──▶ 手机
  ▲ hook 状态(transcript 路径、标签)      手机的 say / key / img ──▶ remote/convo.rs::handle ──▶ RootView::say_to_tab_with ──▶ 终端
```

- **`gtree_core::convo`**:`parse_line`(一行 → 0..n 个事件,最外层 `type` 白名单、`Debug` 只打印长度)、`Tail`(按字节偏移增量读,只读到最后一个换行,
  文件变短 = 重写 → `epoch + 1`)、`start_of_turns_before`(从某个偏移往回按 64KB 块扫,找倒数第 N 次真人提问)、`skills`(会话开头的 `skill_listing`)。
  196MB 的记录整份解析 113ms、取最后 3 轮 58ms(release)。
- **`gtree-remote::convo`**:只管消息格式(`parse`、游标 `cursor`、图片分块 `ImgUpload`:按序、看文件头认格式、上限 8MB)和路由;`Host::convo_attach` 默认 NotFound。
- **`gtree-ui/remote/convo.rs`**:每个有手机看着的标签一个 `Sess`,**读文件在它自己的线程里**(`reader`:接上时 `init` 或按游标补 `ev`、每 250ms 增量、
  `before` 翻页、`Switch` 换会话);界面线程每拍(远程服务循环里)找标签对应的会话记录(`tab_sessions` 的 `transcript`,校验在
  `~/.claude/projects` 下;没装 hook 时用续接标签的会话 id + 起始目录)、合状态(`combine_phase` + 屏幕状态栏的模式,变了才发)、处理发话 / 按键 / 图片块。
  没人看了会话连读线程一起结束。
- **`views/say.rs`**:往终端里替人打字的唯一入口(委派 `rpc_send_input`、协作视图转交 `paste_into_claude`、重启后 `send_continue`、手机发话)。
  规则在 `gate`(纯函数,有测试)+ 输入框判断 `gpui_term::prompt::prompt_input`(只收不暗淡的字,建议下一句不算草稿)+ 括号粘贴;
  `SayPolicy::User` 忙时也发(Claude Code 排队),委派 / 接着做忙时拒绝。带图片时先逐张括号粘贴路径。

## 手机远程:授权提示、推送、静态站(gtree-core/cc_prompt.rs、gtree-remote/push.rs、scripts/build-mobile-web.sh)

- **授权提示**(`cc_prompt`):`parse(屏幕, hook 状态)` 只在 hook 说 `Waiting` 时解析,只认「编号从 1 连续、恰好一项带 `❯`」的菜单;详情取到这块提示的
  顶框线(2.x 是一条实线,命令夹在虚线 `╌` 之间),顶框线滚出屏幕时标 `truncated`。手机按选项要带 `Fingerprint`(问句 / 详情 / 选项三个 sha256 前缀,
  光标位置不算),电脑用 `confirm_key` 当场重新解析、对上才返回要按的键。真实样本在 `cc_prompt_samples/`(Claude Code 升级后按 README 重抓)。
- **Web Push**(`push`):VAPID 私钥 `~/.gtree/push-vapid`(0600);RFC 8291 `aes128gcm` 一条记录、明文 ≤3800 字节;ES256 JWT `aud` = 推送服务源、12 小时;
  只往 Apple / FCM / Mozilla / WNS 的 https 地址发(订阅是手机交的,不可信);404 / 410 → `PushError::Gone`,调用方删订阅。阻塞调用,放后台线程。
- **推送接线**:订阅存在设备表的 `Device.push`(`~/.gtree/remote-devices.json`,读盘时重新校验),设备没了订阅就没了;手机经加密通道
  `GET /api/push`(公钥 + 开没开)/ `POST /api/push {sub|null}`。`/sw.js` 由服务内置下发(源文件 `mobile/prototype/sw.js`,`include_str!`;
  nsh 打包不带它,静态站构建脚本另拷一份)。何时推在 `gtree_remote::notify`(纯逻辑):`waiting_items` 从 `/api/agents` 那份 JSON 挑授权 / 提问,
  `remote.rs` 再加 `rpc_cards`;`Notifier` 按「卡 + 开始等的时刻」去重、第一份只记不推;`targets` 跳过前台设备 —— 前台 = 事件 WS 开着且手机
  没说 `{t:"vis",v:false}`(`Server::foreground`)且 45 秒内来过请求(被系统挂起的页面不再 ping)。发送在 `gtree-push` 线程里逐台发。
  推送内容由 `notify::payload` 生成:只有标题(哪条线在等你授权 / 在问你、有委派等你批准)、固定正文、卡 id —— `Item` 不带原文,命令 / 问题进不了推送。
  手机端:`host.js` 的 `push.*` 宿主函数(注册 sw、订阅、退订)、sw 的 `notificationclick` → 开着的页面收 `postMessage` 转成 `push.open` 事件,
  没开着就 `openWindow(<作用域>#open=<卡>)`;`remote/push.ts` 管设置页状态。
- **iOS App 推送**(`apns`,阶段 3,方案 docs/mobile-push-plan.md):App 收不了 Web Push,走**推送转发服务** `push-relay/`(Cloudflare Worker,
  无状态,默认 `push.dobbylab.com`,可自建)。手机直连转发服务 `/v1/register` 拿票(设备令牌 + 电脑公钥,转发服务的密钥加密,电脑解不开),
  经加密通道 `POST /api/push { apns: { relay, ticket, key, exp } }` 交给电脑,存在 `Device.apns`(和 `Device.push` 并列,同样随设备删)。
  `notify::targets` 返回 `Target { id, via: Via::Web | Via::App }`;App 那支在同一个 `gtree-push` 线程里 `apns::send`:同一份 `notify::payload`
  用 `k_push` 加密(ChaCha20-Poly1305)、电脑身份(`remote-host-key`)对请求体签名、POST `<relay>/v1/push`;转发服务回 410 → `drop_apns`。
  转发服务地址只收 https 域名、连之前查解析出的地址是公网。格式和 `push-relay/test/vectors.json` 对拍。
- **设备身份**(`ident` + `devices`,B13 第 5 步②):加密通道的 `e2e::Channel` 带着这次握手的 `Binding`(k_conf、msg1、msg2),
  `ident::verify` 用它验 hello 的 Ed25519 签名(`verify_strict`)、核对 Ns 承诺、算这次连接的校验码。设备表按 `Claim` 查:
  `Signed{key, legacy}`(按公钥 → 按公钥算出的 id → 按老 id 迁移,迁移只对没绑钥匙的记录做一次)/ `Unsigned(id)`(旧手机,记录已绑钥匙则 `Rekeyed`)/
  `Internal(id)`(会话转进来的回环请求,带的是记录 id)。`Device.key` 存进 `remote-devices.json`;待确认的 `PendingDevice` 带公钥和这次的校验码,
  校验码变了 `check_claim` 回 `NewPending`(界面刷新提示,不占限流)。手机端算法在 `remote/ident.ts`,钥匙存取在 `device.ts`(WebCrypto 不可导出 → noble 种子)。
- **静态站**:`scripts/build-mobile-web.sh` 用 nsh 打 web 包、生成 `_headers`(CSP 见 mobile.md「m.dobbylab.com 部署」);二维码地址 `tunnel::static_site_url`
  已写好、部署前不接。
- **电脑自己提供的网页**:`remote::web_root()` 先看 `GTREE_MOBILE_WEB`(调试版),否则用 `<App>/Contents/Resources/mobile-web`(要有 `index.html`)。
  `scripts/bundle-macos.sh` 打包时调 `build-mobile-web.sh` 构建同一版本的网页拷进去(签名之前,去掉 Pages 专用的 `_headers`),缺依赖打包失败;
  `publish-macos.sh` 发版前再查一次。
- **中继托管页面(H1)**:同一份构建由 `gtree-relay` 的 `scripts/sync-page.sh` 放进中继 `public/`。`Tunnel` 每次连前读中继 `/healthz` 的 `pages`
  (`Tunnel::pages()`),界面服务循环里 `sync_relay_pages` 发现变了就换中继那一项的地址(`Entry::relay_urls` 存着旧 / 新两种,`relay_entry_url` 选)、重画二维码;
  `pages ≥ 1` 时隧道的 `on_hreq` / `on_wopen` 只放 `/healthz` / `/__e2e__`(`hosted_allows`)。

## 手机 App 的原生外壳:钥匙串、局域网发现(iOS App 阶段 2;mobile/prototype/native、gtree-dnssd、gtree-remote/mdns.rs)

- **App 自带 Rust 模块**:`mobile/prototype/nsh.json` 的 `"rust": "native"` → crate `gtree-native`(自己是一个 Cargo 工作区),
  `#[native_module("gtree/native")]` 导出 `Keychain`、`Bonjour` 两个模块给 TSX。nsh 给 App 另生成工作区(`.nsh/rust`)把它编进 iOS 宿主和网页版的 wasm;
  网页版 / 别的平台上 `available()` 是 false,TS 自动退回。nsh 源码从哪来:`Cargo.toml` 写 `nsh-core = "0.5.0"`,本机由
  `mobile/prototype/.cargo/config.toml` 的 `[patch.crates-io]` 指到 nsh 仓库(`scripts/mobile-native-setup.sh` 生成,不进 git;
  `build-mobile-web.sh` / `build-mobile-ios.sh` 先跑它)。iOS 要用带 `aarch64-apple-ios-sim` 的工具链(`RUSTUP_TOOLCHAIN=stable`)。
- **钥匙串**:`native/src/keychain_ios.rs`(SecItem*,service `com.dobbylab.gtree.pairing`、account = 键,`AfterFirstUnlockThisDeviceOnly`、
  `Synchronizable = false`)。TS 侧规则在 `remote/secure.ts`(纯函数:钥匙串优先、读不了用 Storage、写不进退回 Storage、搬迁先写再读回核对再删明文),
  接线在 `remote/secret.ts`(`secrets`);只有 `boot.ts` 的连接配置和 `device.ts` 的设备钥匙走它(`SECRET_KEYS`),终端缓存 / 首屏快照不是凭据,照旧 Storage。
- **局域网发现**:
  ```
  电脑 remote.rs::start ──(开着局域网那条路)──▶ gtree_remote::mdns::Advert(后台线程注册,丢掉即注销)──▶ gtree_dnssd::Registration
        实例名 = HMAC-SHA256(连接码, "gtree-mdns v1") 前 8 字节十六进制,TXT 只有 v=1,只在局域网 IP 所在的网卡上广播
  手机 client.ts::discover(连不上一轮后 / 回到前台 / 走着中继,按原因节流)──▶ discover.ts ──▶ 原生 Bonjour.browse(gtree_dnssd::browse,
        只解析名字对得上的,几秒就停)──▶ mdns.ts::routesFromFound(私有 IPv4、最多 4 条)──▶ E2EChannel.addFound(只并进「这一轮会试的路」,不存)
  ```
  电脑在 state 里给了路线就以它为准、发现的清掉;发现的地址只是线索,握手、电脑签名、设备签名照旧。`gtree-dnssd` 是 dns_sd 的最小 FFI
  (注册 / 浏览 + 解析 + 取地址,单线程 poll 到点就停),电脑和手机共用,只在 Apple 平台有实现。标记两边对拍:`remote/mdns-vectors.json`。
  `GTREE_MDNS=0` 不广播,`GTREE_MDNS_LOCAL=1`(测试)只在本机可见。

## 远程访问在用时别睡、只让主实例开服务(keep_awake.rs + remote.rs)

- **别睡**:`agent_watch` 每 2 秒那轮扫描末尾判断「远程服务开着(`RemoteState.info`)且(有手机连着 `phones > 0` 或有 agent 在干活)」,
  成立就持有 IOKit 断言 `PreventUserIdleSystemSleep`(`keep_awake::set`,同 `caffeinate -i`:只挡空闲睡眠,合盖 / 手动睡眠照常,屏幕照常熄),
  不成立立刻释放。`pmset -g assertions` 里能看到 gtree 的原因说明。
- **只主实例开服务**:`remote::start` 开头看 `open_request::listening()`(在听单实例通道的才是主实例),不是就不监听端口、不连中继;
  `GTREE_REMOTE=1` 强制开(调试)。
- **调试实例 Dock 角标挂「DEV」**(`notify::set_dock_badge`,裸二进制才挂):裸跑的图标和进程名都和正式版一样,用户会以为开了好几个正式版。

## Tailscale 检测(gtree-remote/tailscale.rs + remote.rs::detect_tailscale)

- **绝不执行 Tailscale.app 里的程序**(2026-11-07 用户定):执行 App 包里的 `Contents/MacOS/Tailscale` 会把 App 拉起来、按它的设置自动连 VPN。
  `detect()`:①`getifaddrs` 读网卡找 100.64/10(不起进程)→ 有就 `Ready`;②有地址时才找**独立安装的**命令行拿 MagicDNS 名字
  (PATH + `/opt/homebrew/bin`、`/usr/local/bin`;`canonicalize` 后在 `.app` 包里的、`#!` 开头的包装脚本都不用,`is_standalone_cli`),
  `status --json` 3 秒超时,拿不到就只给地址;③没地址只看 `/Applications/Tailscale.app`、`~/Applications/Tailscale.app`、命令行在不在 → `NotLoggedIn` / `NotInstalled`。
- **只在用户要的时候跑**:`remote::init`(偏好是 Tailscale 时)、`set_method(Tailscale)`、设置里「重新检测」;设置页渲染只读 `RemoteState.ts`。
  `GTREE_TAILSCALE=missing|loggedout|<ip>[,<名字>]` 调试时直接指定结果。

## 交接:任务 + 换个 agent 接着做(core/task.rs、quota.rs + net/handoff.rs + views/handoff_card.rs)

设计见 [handoff.md](handoff.md)。数据流:

```
hook(SessionStart / UserPromptSubmit / StopFailure)── gtree agent-event ──▶ handoff::on_hook(同一次进程、同一个账本连接)
      会话挂任务:第一句真人提问新建 / 环境里有 GTREE_TASK 挂上去 / --resume 会话 id 不变沿用;P1 的中断 → interrupt;再说话 → resume
Stop ── gtree checkpoint(后台)── Ledger::record_turn:turns.task 用子查询按会话取;时间线记 turn(结论开头 + 检查点)

入口:MCP handoff / gtree handoff <agent> / 界面(提示条、标签右键)
  └▶ handoff::resolve_task(显式 id > 调用方会话 > 这条线最近的任务)
  └▶ handoff::prepare:原 agent 还在干活(状态文件忙、没失联、进程在)→ NeedsStop(MCP 回说明,命令行要 --force,界面写进主按钮);
       否则 gather(账本轮次 / 事件里的真人提问 / 会话记录末尾 512KB 的 TODO 和最后正常回复 / git diff --stat)→ task::brief(≤6KB)
  └▶ 界面开着:gui_rpc Cmd::Handoff → 决策卡 → spawn_handoff(同一 worktree、spawn_command 首句 = 交接包、env GTREE_TASK)→ 回 {tab, agent}
     → 调用方 commit(记 handoff、owner 换成接手方,会话 id 等它的 SessionStart 带 GTREE_TASK 来补)
     界面没开(只有命令行):commit 后就地 exec 目标 agent(AgentProvider::exec_argv,不经 shell)
```

- **账本 v5**:`tasks`(id、workdir、goal、status、owner_agent / owner_session、created / updated、interrupt_kind、resume_at、transcript)、
  `task_events`(task_id、ts、kind = start / turn / handoff / interrupt / resume / done、agent、session、detail、checkpoint),`turns.task`。
  「会话属于哪个任务」= 它在 task_events 里最近一条(`task_events_session` 索引),不另建映射表。`meta.tasks_rev` 由触发器维护(同 links_rev),
  界面问「任务变了没」只读一行。90 天没动静的任务连时间线一起清(`prune_old`)。
- **性能**:hook 里只在三个低频事件上做(一次索引查 + 一两条写),PreToolUse 不碰;交接包现拼现用,1 万条时间线 + 10MB 会话记录
  release 1.2ms(debug 6ms,不含 `git diff --stat`)。候选可用状态(`AgentProvider::availability`:Codex `codex login status` + 最新 rollout 的
  `rate_limits`;Claude 本地凭据 + P1 的「额度用完」)只在卡片打开时后台读一次,慢的部分缓存 60 秒。没有新的轮询 / 定时器。
- **界面状态**放 Global(`HandoffUi`):当前卡片、「原标签 → 接手标签」。交回的通知挂在 agent_watch 每轮扫描后(`notify_hand_back`),每对一次。
- MCP 工具 `handoff`(要界面;界面没开时提示用户跑 `gtree handoff`)、`task`(时间线分页,最多 100 条一页)。Codex / Antigravity 用的是同一个 `gtree mcp`。

## 委派与 agent 插件(gtree-net/gui_rpc.rs、orchestrate.rs、plugins.rs + views/gui_rpc.rs)

agent 指挥别的 agent 干活 = **基础能力**(gtree 提供)+ **插件**(把基础能力组合成工作流)。

```
claude ──MCP──▶ gtree mcp ──┬─ wait_tab_idle / read_tab_result:只读状态文件 + 会话 jsonl(orchestrate.rs),界面不开也能用
                            ├─ list_tabs / read_tab_screen / open_agent_tab / send_to_tab / request_approval
                            │     └─ gui.sock v2:一行 {"v":2,"rpc":Cmd} → 界面主线程执行 → 一行 Reply
                            │         要用户点的回 Pending{id},用户点了界面写 ~/.gtree/rpc/<id>.json,MCP 轮询;Esc → Withdraw
                            └─ 插件工具:/bin/sh <插件>/run.sh(进程组,Esc 整组结束),脚本里 `gtree call <工具> k=v` 回到上面
```

- **批准在界面强制**(`views/gui_rpc.rs`):`OpenTab` / `SendInput` 一律先进待批准列表、右下角弹卡片,不看调用方怎么说;
  待批准列表放 Global(`RpcState`),不加 RootView 字段。卡片只显示发起进程还活着的(`Origin.pid`)。用户不在 gtree 前面时发系统通知。
  **手机也是一个按按钮的地方**:`rpc_cards` 交出待批卡片(入队时算好目标、程序名),`remote.rs::with_delegates` 并进 `/api/agents` 的
  `delegates`,卡片 id 集合一变就 `set_agents` 重推;手机 `POST /api/delegate` → `Host::decide_delegate` → `Req::Delegate` → 服务循环里
  `update_in` 拿窗口调 `rpc_decide_remote`(要开标签,必须有 window)。点卡片、⌘↩、手机三条路都经 `RpcState::take` 取卡:只有第一次取得到,
  后到的什么都不做(手机收 409 `gone`)。「总是允许」(`rpc_always_allow`)不暴露给手机。
- **找界面**:先 `GTREE_SOCK`(内嵌终端注入,claude 起的 `gtree mcp` 继承),再试正式版 / Dev 版的 socket;路径规则 `gui_rpc::socket_for` 两头共用。
- **通道本身的防护**(2026-11-07):`~/.gtree` 0700(界面启动时改,老目录也改)、socket 0600;一行请求最多 `MAX_LINE`(512KB,超了回 `bad request`);
  待批准的 id 随机、`Pending` 另带随机 `nonce`,界面写结果文件时带上它,MCP 读到 nonce 对不上就删掉接着等(`read_result`)—— 别的进程提前在 `rpc/`
  里放一份「批准了」骗不过去;老版本界面不给 nonce 时不核对。读屏(`ReadScreen`)不弹卡片,但和要批准的命令一样按 socket 对端认来源,
  认不出是哪个 agent(进程链上没有 claude / codex)直接拒。
- **「做完了」怎么认**(`orchestrate::wait`):hook 状态 Idle,或 Waiting 但内容是 `IDLE_WAIT_MESSAGE`(答完在等你说话)= 做完;
  其余 Waiting = 要人处理,立刻返回。「还没开始」和「已经做完」都是空闲 —— 记下派活时间(`~/.gtree/rpc/kicks/<标签>`,插件里开和等是两个进程;同时记账本里那条委派的 id,等到结局时回写),
  派活之后有过一轮就算动过;否则要先看到它忙过。
- **护栏**(`views/gui_rpc.rs::check_limits`,批准前、批准后各查一次):委派出去的标签用 `spawn_delegated` 起,命令里
  `export GTREE_DELEGATE_DEPTH=<层>`;claude 起的 `gtree mcp` 继承它(实测 Claude Code 把整份环境传给 stdio MCP 服务),
  `Origin.depth` ≥ `MAX_DEPTH`(2)就拒绝。环境变量是调用方能改的(Bash 里 `env -u`),所以层数**以界面自己认的为准**:服务线程用
  `LOCAL_PEERPID` 拿 socket 对端进程号、`agent_origin_of` 沿父进程链找到 claude / codex 进程,界面查 hook 状态里哪个会话是这个进程、
  在哪个委派开出来的标签里(`RpcState.delegated` 记着每个标签的层数),取二者较大的。同时在干活(hook / 标题是 Working / Tool)的委派标签 ≥ `MAX_ACTIVE`(4)也拒绝。
- **账本生命周期**:委派记录由 MCP 进程写(不占界面主线程):开标签前 `Pending`,批准后 `Running`,`wait_tab_idle` 拿到结局回写
  `Done` / `Failed`,拒绝 `Rejected`。发起方没在等(`wait=false`)时,被委派方每轮 Stop 后的后台检查点进程(`gtree checkpoint`,
  继承 hook 环境里的 `GTREE_TAB`)等 3 秒看那条委派还在 `Running`,就给发起方留「[自动] 做完了 + 结论」并标 `Done`
  (`orchestrate::on_delegated_turn_done`)。
- **总是允许**:偏好 `delegate.trusted`,一行一对「来源项目根 \t 目标项目根」。**来源以界面认的为准**:服务线程
  `Peer::of`(对端进程 → `agent_origin_of` → `process_cwd` → 项目根),认不出(双 fork 脱离进程链等)= None → 一律弹卡片、
  卡片标「认不出来源」、不给「总是允许」。受信任的 `OpenTab` 直接 `rpc_execute` 并弹轻提示;`SendInput` 免批准只限
  `RpcState.delegated` 里的标签(用户自己开的会话一律问)。护栏照查。
- **收尾**:委派标签被关 → 10 秒巡检把那条委派记 `Failed`;`wait` 里「在干活」但 hook 3 分钟没动静就问界面标题(Esc 打断不一定有 Stop);
  所有收尾走 `Ledger::finish_running_link`(只改还在 `running` 的),发起方的等待和被委派方的自动通知谁先改成功谁说话。
- **插件**(`plugins.rs`):只从 `~/.gtree/plugins/` 和内置的读(内置的编译进二进制,用到时写到 `~/.gtree/plugins/.builtin/`),
  **不从仓库里读**(克隆下来的仓库不能带插件进来)。同名用户插件顶替内置的;名字不能和自带工具重名。参数以 `GTREE_ARG_<大写>` 环境变量给,
  PATH 最前是当前这个 gtree。插件目录变了 → MCP 发 `notifications/tools/list_changed`(capabilities 声明 `listChanged`)。

## 从外面打开路径(open_request.rs + cli_install.rs + views/open_paths.rs)

三个来源,一个入口:

```
gtree <路径>[:行[:列]](main.rs → open_request::run_cli)
    │ 按调用处 cwd 解析成绝对路径,一行 JSON {"v":1,"open":[{path,line,col}]}
    ▼  Unix socket:~/.gtree/gui.sock(正式版)/ gui-dev.sock(Dev 版、cargo run);内嵌终端里优先 $GTREE_SOCK
    │  (路径超过 103 字节时两头都改用 /tmp/gtree-<uid>/<HOME 短哈希>-gui[-dev].sock,目录 0700、须归当前用户)
open_request::serve(界面里的一个线程,收到回 "ok")──┐
Finder 打开方式 / open -a(app.on_open_urls,file:// 网址)──┼─→ async_channel ─→ 主线程 app::dispatch_open
内嵌终端 ⌘ 点 path:line:col(image_preview::attach 的链接处理)──────────────────→ RootView::open_requests
```

- **谁听通道**:`open_request::should_listen` —— 调试 / 截图实例(`background::enabled()`)不听,`GTREE_LISTEN=1/0` 强制。
  启动时 socket 文件已在:连得上 = 别的实例在听,自己不听;连不上 = 上次没删干净(被杀 / 崩了),删掉重建。退出时删(`cleanup`)。
  这样临时实例不会像 `gui.pid` 那样把正开着的界面「顶掉」。
- **socket 路径**:`open_request::socket_for` —— 服务端、客户端同一规则。`~/.gtree/gui.sock` 超过 Unix socket 上限(104 字节含 NUL)
  时退到 `/tmp/gtree-<uid>/<sha256(HOME) 前 8 位>-gui.sock`(用固定的 `/tmp` 不用 `$TMPDIR`:Finder 起的界面和终端里的命令环境不同,
  两头必须算出同一个);那个目录不存在就建成 0700,已存在却不归当前用户 / 是符号链接 / 权限放开了就不用(界面不听、命令行不连)。
- **客户端连不上**:`.app` 里的 `open -a <bundle>` 拉起(不挂在终端),裸二进制另起一个新进程组、stdio 都关掉的进程,然后每 250ms 重试送达,
  最多 30 秒。送达 = 界面回了 `ok`。
- **界面这头**(`views/open_paths.rs`):后台按路径找项目根(`discover_workspace_root`)和所在 worktree(`worktree_of`),回主线程:
  文件夹 → 打开 / 切到项目 + `pending_worktree`;文件 → 同上 + `pending_open`,每帧(和 `apply_pending_worktree` 一起)看那条线
  真切过去了再 `open_file_in_main(rel, 行列)`(列表可能还在后台读,20 秒没出现就算了);不在 git 里的文件 → 文件窗口;
  不在了 → 通知。项目按 `same_path` 认已打开的(`/tmp` 与 `/private/tmp` 算同一个)。
- **PATH**:内嵌终端的环境里 `~/.gtree/bin` 前置、`GTREE_SOCK` = 本实例在听的 socket。系统终端靠「安装 gtree 命令」(`cli_install.rs`):
  安装脚本(`gtree install-cli --auto`)和正式版首次启动(`app.rs` → `cli_install::auto_install`,只一次,记在 settings.json 的
  `cli_auto_installed`)默认装上。按 `/opt/homebrew/bin`、`/usr/local/bin`、`~/.local/bin`、`~/bin` 找第一个在**登录 shell 的 PATH**
  里、名字空着、建得了软链的目录,软链 → 固定入口;都不行在 shell 配置末尾加一行带标记的 PATH(zsh / bash / fish 各自的文件)。入口
  `~/.gtree/bin/gtree` 不存在才按当前可执行文件补一个,已有的不动(它的模板一变,所有装了 Claude Code 集成的人都会变「需要更新」)。
  卸载(含卸载 gtree)扫所有候选目录与配置文件,只删指向自己的软链和带标记的行。
- **终端链接**:gpui-term 的 `TerminalView::set_link_filter` —— 规则只看字面(`FILE_POS_PATTERN`:要有扩展名,可带 `:行:列`),
  filter 再要求文件真存在,不存在的不画下划线、点了也不当网址去开(没人接管的链接里只要带 `:` 就会被当网址交给浏览器)。

## 时间线 / 快照与 AI 标注

- 时间线(取代快照):每轮的记录在账本 `turns` 表,改动在检查点(`refs/gtree/agent/<会话>`,
  见 agent-network.md 的 P2)。界面读 `turns_for_workdir`,选中一轮算 `<检查点>^..<检查点>`
  的 tree diff(`compute_ref_diff`),结果放进 `snap_files` 复用 Diff 的列表与内容区。
  检查点的父提交:这个 worktree 最近的检查点(不论哪个会话)→ 本会话上一个 → HEAD,
  取第一个以当前 HEAD 为祖先的 —— 所以新会话第一轮不会把上个会话没提交的改动算成自己的。
  恢复(`memory::restore`)只写回这一轮动过的文件,不碰暂存区和分支。
- 旧版快照:每 worktree 环形 5 轮,记录未提交改动,支持对比/整体或单文件回滚。
  Stop hook 已不再记、install-claude 也不再往 CLAUDE.md 加「手动跑 gtree snapshot」的
  prompt(重装时删掉旧的那段);`gtree snapshot` 命令和已有数据保留,时间线里有只读入口。
- AI 标注(gtree-ai,未接入):对没有 label 的快照轮次从 diff 懒生成一句话摘要,
  全部并发但限流(默认 5),按完成顺序写回 Entity,不阻塞渲染。

## 插件

两种「插件」:这里说的是**界面功能插件**(文件预览这类,`crates/gtree-ui/src/plugins/`);**agent 插件**(委派这类给 agent 调用的工作流)
见上面「委派与 agent 插件」。设置 →「插件」一节两种都列。

界面功能插件 = 设置里能单独开关的功能,现在全是**内置、不增加包体积**的:

- **Markdown 预览**:gpui-component 自带的 `TextView::markdown`。文件页的编辑器照常装 md 源码,预览取编辑器里的内容,
  所以切去源码改了、切回来就是改过的样子。看源码 / 预览记在 `RootView.md_source`(默认预览)。
- **PDF 预览**(`plugins/pdf.rs`):系统 CoreGraphics(`CGPDFDocument` → 位图上下文画页),纯 C、线程安全,后台线程画。
  `PdfView` 是独立 Entity,只画眼前那几页、一次一页,自己持有 `RenderImage`、最多留 8 页,其余 `drop_image` ——
  不走 `img(path)`,那会进全局资源缓存永不淘汰。页高用 `aspect_ratio` 跟着宽度,放在 `gpui::list` 里。Windows / Linux 暂不支持(插件页灰着)。
- 开关存 `~/.gtree/settings.json` 的 `plugin.<id>`(0 / 1,没有 = 开),读一次缓存;`plugins::viewer_for(path)` 决定文件由谁预览。
  关掉的插件不出现在文件页和 ⌘⇧P。
- **以后要按需下载的插件**(带大型库的):做成独立的小程序,用户点「安装」才下载、校验签名,gtree 走 stdin / stdout 跟它说话。
  不做进程内动态加载 —— Rust 没有稳定 ABI。插件页那一行从开关换成「安装」,别的不变。

**命令面板(⌘⇧P)**和 ⌘P 是同一个浮层:输入以 `>` 开头 = 找命令。命令就是菜单 / 快捷键背后的 action(`quick_open::commands`),
执行时把焦点还给根视图再 `window.dispatch_action` —— 和按快捷键同一条路。只列眼下做得了的(不在 AI 视图就没有「新开会话」)。
插件的命令(「Markdown:切换预览 / 源码」「插件…」)也在这里加。
