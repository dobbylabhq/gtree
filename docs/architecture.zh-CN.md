# 架构

> English: [architecture.md](architecture.md)

gtree 怎么分层、数据怎么流。界面行为见 [ui.zh-CN.md](ui.zh-CN.md),构建与运行见 [development.zh-CN.md](development.zh-CN.md)。

## 目录结构

```
gtree/
├── docs/                     ← 文档
├── integrations/claude-code/ ← Claude Code 集成(hook + prompt + 安装说明)
├── Cargo.toml                ← workspace 根
└── crates/
    ├── gtree-core/           ← 纯 Git 逻辑,不依赖 UI、不依赖 AI
    │   └── src/
    │       ├── repo.rs       ← Repository 句柄(打开 / 校验)
    │       ├── worktree.rs   ← worktree 枚举、ahead/behind、未提交计数
    │       ├── branch.rs     ← 分支列表(按 tip 时间、本地优先)
    │       ├── graph.rs      ← commit DAG + 泳道布局
    │       ├── diff.rs       ← 跨 rev 的 tree-to-tree diff(imara 行级 hunk);未提交改动分已暂存 / 未暂存两边
    │       ├── hunk.rs       ← 按块暂存 / 取消暂存 / 撤销:单块补丁 + `git apply`
    │       ├── git_ops.rs    ← 写操作,shell 调系统 git
    │       ├── fs_filter.rs  ← 文件监听事件归到 worktree、按 .gitignore 过滤
    │       ├── snapshot.rs   ← 旧版工作区快照
    │       ├── agent.rs      ← agent 会话状态(hook 事件 → 阶段 / detail)
    │       ├── hook_adapter.rs ← 各家 agent 的 hook 契约(合格的放行响应)
    │       ├── interrupt.rs  ← 认出「被迫停下」(额度用完、限流、断网……)
    │       ├── transcript.rs ← 会话记录(jsonl)内容块 → 对话条目 → 终端文本
    │       ├── claude_sessions.rs ← 历史会话索引(Claude Code / Codex / Antigravity),按 cwd 归到仓库
    │       ├── convo.rs      ← 会话记录 → 手机对话视图的事件
    │       ├── cc_prompt.rs  ← 从屏幕上解析 Claude Code 的授权提示
    │       ├── task.rs / quota.rs ← 交接任务、agent 是否可用
    │       ├── mr.rs         ← 经 glab / gh 查 MR / PR 状态
    │       ├── filetree.rs   ← worktree 文件树(git 视角:已跟踪 / 未跟踪 / 被忽略)
    │       ├── fs_ops.rs     ← 文件树写操作:新建、重命名 / 移动、删除、名字检查
    │       ├── overlap.rs    ← 跨 worktree 文件重叠检测
    │       ├── search.rs     ← 跨文件内容搜索(`git grep`)
    │       └── symbols.rs    ← 跳到定义的符号索引(tree-sitter,按名字,不接 LSP)
    ├── gtree-ai/             ← 可选的 AI 层(diff 标注 / 摘要;尚未接入)
    ├── gtree-net/            ← 跨项目 agent 协作(见 agent-network.zh-CN.md)
    │   └── src/
    │       ├── ledger.rs     ← 跨项目账本:~/.gtree/gtree.db(SQLite,WAL,多进程写)
    │       ├── deps.rs       ← 项目依赖识别(Cargo / npm / go.mod)
    │       ├── look.rs       ← 「看」:所有项目上的 agent 与 worktree;新会话的上下文
    │       ├── ask.rs        ← 「问」:对方会话的分身回答(claude -p --resume --fork-session)
    │       ├── guard.rs      ← 改文件撞车提醒、agent 之间留话
    │       ├── handoff.rs / memory.rs ← 交接、轮次、检查点
    │       ├── gui_rpc.rs / orchestrate.rs / plugins.rs ← 委派与 agent 插件
    │       ├── team.rs / team_crypto.rs ← 经 git ref 看队友进行中的改动,签名 / 加密
    │       ├── sim_*.rs      ← 模拟器的 MCP 工具
    │       └── mcp.rs        ← `gtree mcp`:给 agent 的 MCP 服务(stdio JSON-RPC)
    ├── gtree-sim/            ← 内置 iOS 模拟器(不依赖 git / gpui)
    │   └── src/  simctl.rs、registry.rs、build.rs、display.rs(IOSurface)、hid.rs(触摸 / 按键)、
    │             ax*.rs(无障碍树)、models.rs、download.rs、applog.rs、crash.rs、appdata.rs、objc.rs
    ├── gtree-remote/         ← 手机远程服务:HTTP / WS、端到端加密通道、设备、推送、中继隧道、mDNS
    ├── gtree-dnssd/          ← 最小的 Bonjour(dns_sd)FFI,电脑和手机 App 共用
    ├── gpui-term/            ← 独立的可嵌入 GPUI 终端(MIT OR Apache-2.0,见它的 README)
    └── gtree-ui/             ← GPUI 应用
        └── src/
            ├── main.rs       ← 入口 + 子命令(snapshot / agent-event / install-claude / mcp / session-context /
            │                    edit-guard / checkpoint / handoff / call / team-sync / …)
            ├── app.rs        ← 建窗、全局快捷键、启动参数(--tab / --select / --snapshot)
            ├── claude_integration.rs、codex_integration.rs、antigravity_integration.rs ← 三家 agent 的集成
            ├── agent_providers/ ← 各家 agent 的知识(claude.rs / codex.rs / antigravity.rs:启动命令、会话记录、续接、可用性)
            ├── hook_kit.rs   ← 生成装进别家 agent 的 hook 脚本 / 命令(fail-open)
            ├── open_request.rs ← `gtree <路径>`、单实例通道、冷启动拉起界面
            ├── cli_install.rs ← 把 `gtree` 命令装进 PATH
            ├── updater.rs    ← 正式版自动更新
            ├── prefs.rs      ← 偏好 ~/.gtree/settings.json
            ├── capture.rs    ← 截 gtree 自己的窗口(不要屏幕录制权限)
            ├── remote.rs、remote/ ← 界面和 gtree-remote 之间的接线
            ├── plugins/      ← 界面功能插件(Markdown 预览、PDF 预览)
            ├── i18n/         ← 界面文案(en / ja / zh),一个区域一个文件
            ├── state/        ← Entity 层:workspace.rs、history.rs、network.rs、file_buffer.rs、file_ops.rs
            └── views/        ← View 层,大致一个视图一个文件(root、chrome、sidebar、overview、graph_view、
                                 diff_view、file、file_tab、panes、ai_terminal、chat、network、settings/、onboarding、…)
```

多数视图是分散在同一 crate 各文件里的 `impl RootView`,共享 `RootView` 的 `pub(crate)` 字段:不用把状态拆成很多 Entity,改某个视图也不用在几千行里找位置。`views/chat.rs` 是例外:它接一个 `ChatRender` 参数结构体、不碰 `RootView` 内部 —— 新视图照它写。

## 分层(最重要的规则)

```
gtree-core        ← 只懂 git;不碰 UI、不碰 AI
    ↓ 返回普通 Rust 类型(不序列化)
gtree-ai          ← 只懂 AI API;吃 gtree-core 的元数据结构体(尚未接入界面)
gtree-net         ← 跨项目:账本、依赖、看 / 问、MCP。依赖 gtree-core 和 gtree-sim
gtree-sim         ← 只管 iOS 模拟器(Xcode 私有框架 + simctl)
gtree-remote      ← 给手机的 HTTP / WS / 协议;不认识 GPUI(界面实现 `Host`)
gtree-ui (state/) ← 持有 core / net / sim / remote 的输出,驱动界面
    ↓ cx.notify()
gtree-ui (views/) ← 只渲染,不放业务逻辑
```

**硬规则**:`views/` 里的代码不直接调 gitoxide,一律经 `state/` 的 Entity。

## GPUI Entity 模型

```
用户操作 (View) ── cx.update(&entity, |state, cx| ...) ──▶ Entity(业务逻辑)
                                                              │ cx.notify()
                                            View 重新渲染 ◀───┘(只读 state 的纯函数)
```

没有 channel、没有 `Arc<Mutex>`、没有消息队列。状态同步更新,渲染由 GPUI 调度。重的 git 操作放 `cx.background_executor().spawn(...)`,完成后 `entity.update()` 写回。

### 缓存区块与转圈覆盖层(views/section.rs、views/tick.rs)

GPUI 每帧都从根视图起重建元素树,根视图永远不缓存。让窗口出帧的是:任何视图的 `notify`(沿祖先链标脏),以及**上一帧渲染时读过的任何 Entity** 的 `notify`。gtree 的界面大多是 `impl RootView`,所以要把每帧真正重建的部分压小:

```
RootView(薄外壳:工具条、状态栏、浮层;每帧重建)
 ├─ Section::Sidebar ─┐ 缓存视图:没被标脏就复用上一帧的排版和绘制;
 ├─ Section::Main     │   它们订阅 RootView,RootView notify 时整块重建
 │    └─ TerminalView ┤   (本身也缓存;终端输出只重画它自己)
 ├─ Section::Files   ─┘
 └─ SpinOverlay        每 80ms 画一次所有转圈 / 铃铛,只标脏它自己和 RootView
```

- 缓存视图**不会**因为它读过的非视图 Entity 变了而失效。区块里新读一种非视图 Entity(`WorkspaceState`、`HistoryState`、`NetworkState`、`FileBuffer`、终端)时,要让它变化时 notify RootView。全局状态(设置、更新卡片、远程)改完调 `refresh_windows()`,它绕过所有缓存。
- 终端:外层要用的(标题认出的状态、话题、退出、手机在操作)缓存在 `TabGuard.outer`(`OuterState`),渲染只读这份,所以看不见的标签有输出也不出帧。终端标题里看不出会话的 agent(`AgentProvider::title_reports_session` 为 false:Codex、Antigravity),标签名缓存在 `TabGuard.alt_name`,由 `agent_watch` 每轮的 `refresh_tab_names` 算(hook 报的最近一句提问,其次续接会话的标题)。这类标签拿不到状态时按「开着、空闲」算(`ai_terminal::tab_phase`)。
- 转圈:区块里的 `tick::anim_icon` 只在 paint 时登记位置 / 裁剪框 / 颜色,`SpinOverlay` 按 80ms 节拍(12.5fps)统一画。叠在滚动内容上面的东西(侧栏吸顶标题)用 `tick::occluder` 标出。常驻动画别用 `with_animation` / `request_animation_frame` —— 它们每帧重画整个窗口。
- 会话恢复(`views/session_restore.rs`):hook 从没报过会话 id 的 agent 标签,记成 `agent` + 空会话 + 起的时间 + 按回车的时间(`Terminal::submit_times`)。启动时拿 agent 自己的提问记录(`AgentProvider::prompt_log`)按时间对(`match_sessions`),对不准的宁可不要也不猜错。补不出来的开回 shell,并提示「要接回最近的对话吗?」,点了跑 `continue_command`(如 `agy --continue`、`codex resume --last`)。

## 关键数据结构(跨层契约)

定义在 `gtree-core`,`gtree-ui` / `gtree-ai` 共用,直接传 Rust 类型、不序列化。

```rust
// graph.rs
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

`WorktreeInfo.head` 是 7 位短 oid,和完整 oid 比要用 `full.starts_with(&short)`。

## 提交图

- `graph::load_graph_filtered(repo, limit, branch)`:从**全部分支 tip + HEAD**(或某一个分支)起 `rev_walk`,按提交时间取 `limit` 条。老分支的 tip 可能排在 `limit` 之外,所以 `must_include` 参数让遍历一直走到目标 oid 为止(有上限),当前 HEAD 所在的分支不会从图上消失。
- `graph::layout(nodes)`:经典 `git log --graph` 泳道分配,产出每行自包含的连线段(上半段 + 下半段),适配 `uniform_list`。界面用 GPU canvas + `PathBuilder` 逐行画贝塞尔连线。

## 自动拉取与本地监听(state/workspace.rs)

- **自动拉取**:激活的 workspace 立刻 `git fetch --all --prune`,之后每 180 秒一次;拉到新引用就静默刷新分支和 ahead/behind。
- **队友进行中的改动**(`gtree-net/src/team.rs`,`load_team`,后台):仓库设了 `gtree.shareLive`(仓库 git config)时,`publish_all` 用临时 index 把每个 worktree 进行中的改动(未提交 + 已提交未推送)拼成树,`commit-tree -p HEAD`,强推到 `refs/gtree/live/<邮箱>/<分支>`(`--no-verify`;不是分支,不触发 CI)。多人仓库另外 `fetch --prune +refs/gtree/live/*:refs/gtree/team/*`。本地改动停顿 10 秒后也推一次(`team_dirty_at`);窗口在前台的多人仓库另有 30 秒一次的队友循环(`start_team_loop`)。`gtree team-sync <仓库>` 推 + 拉一次,手测用。
- **队友身份、签名与加密**(`gtree-net/src/team_crypto.rs`)。有推送权限的人都能推一条自称是某人的 ref,所以内容本身带签名:
  - 每个 git 邮箱一把钥匙(`~/.gtree/team-keys/<邮箱>.key`,0600;种子派生 ed25519 签名钥 + x25519 收信钥)。公钥自签名后推到 `refs/gtree/keys/<人>`,拉到 `refs/gtree/peerkeys/*`。
  - 第一次见面就记住(`~/.gtree/team-keys/known.json`);之后身份变了,那个人的快照和留言一律不收,直到用户确认。
  - 快照的提交说明带 `Gtree-Time` / `Gtree-Sig`(签 谁 / 分支 / 树 / 父 / 时间),验不过的不显示、不参与撞车判断。
  - 留言:一次性 x25519 → ChaCha20-Poly1305,发件人签名;收件端核对签名、收件人、编号、时间窗口(7 天内、不超前 1 小时)、防重放,每位队友最多 20 条待处理。验不过的连远端一起删,记成拒收。
  - 队友写的所有文字进 agent 之前都过 `clean()`(去控制字符、ESC、文字方向符、零宽字符、Unicode 标签字符、变体选择符)和 `defang`。
  - 防刷屏:不认识的人发的留言直接拒收;每人只验最早 20 条留言 / 10 条分支;超过 64KB 的对象不读。
  - 记住的身份表读不出来时(`Trust::Unavailable`)一切先停,什么都不删。
  - 已知限制(TOFU 固有):某人还没开启这个功能时,别人可以抢先用他的邮箱注册身份。
- **本地变更监听**(两个信号,一个 1.5 秒的轮询循环):
  - **`.git` 签名**:`.git` 关键文件(index / HEAD / refs / logs …)的 mtime。变了就全量静默重载(worktree、分支、提交图、status),并清掉忽略规则缓存。
  - **工作区路径**:`notify`(FSEvents / inotify)递归监听项目根,外加根外面的 linked worktree(`sync_fs_watch`)。回调只把路径攒进 `fs_events`(`.git` / `target` / `node_modules` 当场扔掉;一批超过 2 万条算溢出 → 所有 worktree 轻量刷新)。轮询循环在后台把每批过一遍 `gtree_core::fs_filter`:① 按最长前缀归到 worktree(`.claude/worktrees/agent-*` 归它自己);② 按那条 worktree 的忽略规则过滤(gix excludes,每条 worktree 一份缓存,`.gitignore` 变了就重建;已跟踪的文件照算)。只对受影响的 worktree 做**轻量刷新**(`refresh_worktrees`):status + 行数、当前 worktree 的 status 和文件树、经 `OverlapCache` 的重叠。worktree 列表、分支、提交图不动。新加「依赖工作区文件内容」的数据要挂到轻量刷新上,别为它改回全量重载。
- **重载分快慢两趟**:`reload_inner` 先算提交图 / 分支 / worktree / status(gix 进程内,便宜),立刻写回;`reload_merge_state` 把 `detect_overlaps` + `merged_refs`(逐分支 `git merge-tree`,可能几秒)放到独立后台任务。`merged_refs` 以 `refs_signature`(refs/heads、refs/remotes、packed-refs 的 mtime)为缓存键。判单个分支用 `is_merged()`,别用 `merged_refs()`。

## 分支的 MR(core/mr.rs + state/workspace.rs)

- MR / PR 的状态、编号、链接、标题走用户本机的 **`glab`(GitLab,含自建)/ `gh`(GitHub)**,继承用户自己的登录;gtree 不存 token。按 origin 的主机认平台(github → gh,bitbucket → 不查,其余按 GitLab)。
- 命令在用户的**登录 shell**(`$SHELL -lic`)里跑:从 Finder 打开的 App 没有用户的 PATH 和 token。所有分支拼成一段脚本,用 `@@GTREE_MR@@ <下标>` 行分隔;30 秒超时。
- 每条分支只取最新的 MR。没装工具 / 没登录 / 网络错都静默返回空,而且空结果不清掉之前的结果。
- 查询时机:启动、某个 worktree 的分支集合变了、每次自动拉取之后(`Workspace::reload_mrs`,防重入)。结果在 `Workspace.mrs`。
- 侧栏和开始页都用它,而且都**以 MR 为准判「已合并」**(squash 合并 git 认不出)。界面还会写 `mr-merged-branches`,让 hook 用同一口径。

## Agent 状态(core/agent.rs + state/workspace.rs)

链路是单向、无连接的,Claude Code、Codex、Antigravity 三家共用:

```
agent hook ──stdin JSON──▶ `gtree agent-event`(一次性进程,~8ms)
                                   │ 原子写(tmp + rename)
                                   ▼
            <common_dir>/gtree/agent-<worktree>--<会话>.json(每个会话一份)
                                   │ RootView 的 agent_watch 每 2 秒在后台扫所有项目
                                   │ (目录 mtime 签名;没变且 10 秒内解析过就不再解析)
                                   ▼
     一份快照 ──┬─▶ RootView.agent_watch(按 worktree:通知、待处理角标、协作视图)
                ├─▶ WorkspaceState::set_agent_sessions ──▶ 卡片、侧栏、⌘Y
                └─▶ agent_watch::sessions_snapshot ──▶ 手机服务
```

为什么用文件而不是本地 HTTP 端口:不加依赖、不占端口、不用 token,不开放一个本机任意进程都能打的接口;界面没开时事件照样落盘;worktree 删掉时随 `.git` 一起消失。≤2 秒的延迟足够。**这些文件只有 `agent_watch` 一处在读** —— 新代码读它的快照,别自己调 `load_sessions`(尤其别在 `render` 里)。

- `core/agent.rs` 把 hook payload 映射成 `(AgentPhase, detail)`(纯函数,有测试),并负责原子读写。`agent` 字段区分 Claude / Codex / Antigravity;各家 payload 的差异由 `hook_adapter` 抹平。
- hook 带的 `cwd` 会跟着会话里的 `cd` 变,找仓库用 `gix::discover`,别用 `gix::open`。
- `agent_watch` 有自己的 mtime 签名(`agent::signature`),不搭 `.git` 变化的顺风车:agent 在思考 / 等授权时不动任何文件,但「卡住了」要立刻看到。
- 失联降级:`Working` / `Tool` 超过 `STALE_SECS`(10 分钟)没更新就按 `Idle` 显示。
- **按会话存、按 worktree 汇总**:`load_all` / `load_for` 挑一个代表(等你 / 出错 > 在跑 > 空闲,同档取最新)。要全部会话用 `load_sessions` / `sessions_for`。读取时清孤儿(`is_orphan`):目录没了、开它的 gtree 不在了、记下的 `pid` 不在了(还要看可执行文件路径,防进程号复用);没记 `pid` 的一天没有事件就删(`ORPHAN_SECS`)。
- **关标签即清**:终端起的时候带 `GTREE_TAB=<gtree 进程号>-<序号>`,hook 继承它,`agent-event` 记成 `tab`。`TabGuard` drop 时 `forget_tab` 删掉它的状态,3 秒后再删一次(最后一次 hook 可能又写回来)。gtree 崩溃时,标记里的进程号已不在,读取时按孤儿处理。
- **pid + 开在哪**:SessionStart(或还不知道时的第一次 UserPromptSubmit)时,`agent-event` 从自己沿 `ps` 往上找:第一个 agent 祖先(claude / codex / agy)= `pid`,再往上第一个 gtree / `.app` = `host`(显示成「iTerm 里开着 1 个 AI」这类)。
- 会话对到标签:一律按标签标记,别按 worktree 猜。标签图标和跳转目标用 `ai_terminal::combine_phase(hook_phase_of_tab(..), 标题)`;终端标题看得出空闲 / 干活,看不出「等你授权」。
- 子 agent(`isolation: worktree`)的事件带父会话的 id,它的临时 worktree 用完就删;`agent::load_all` 读到目录已不存在的状态文件就删掉。
- **被迫停下**(`core/interrupt.rs`):Claude Code 因 API 错误结束一轮时不发 `Stop`,发 `StopFailure`(payload:`error` 类型、可选 `error_details`、`last_assistant_message`)。`HookAdapter::interruption(payload)` 给出 `Interruption { kind, message, resets_at, at }`,kind ∈ 额度用完 / 限流 / 断网 / 登录过期 / 账号用不了 / 对话太长 / 其他。Antigravity 认 Stop 的 `terminationReason: ERROR`(只按原文归类);Codex 没有对应事件。hook 没给原文或恢复时间时,`apply_event` 读会话记录末尾 ≤64KB 里最后一条 `isApiErrorMessage` 记录补上。「resets 5am (Asia/Shanghai)」这类恢复时间用 jiff 解析。结果存在 `AgentState.interruption`,`phase = Error`,只有下一次 UserPromptSubmit 才清。两个反直觉的归类:`403 Subscription quota is insufficient` 其实是 token / 供应商配置问题(「账号用不了」);`Request blocked … (HTTP 403)` 那句网络提示算「断网」。样本在 `interrupt_samples/`。

## 内嵌终端(crates/gpui-term + views/ai_terminal.rs)

AI 标签在内嵌终端里跑真正的 agent CLI(`claude` / `codex` / `agy`),而不是重做它的界面(plan mode、提问、`/` 命令、MCP 管理……),所以 agent 的新功能不用跟。

`gpui-term` 是**独立的包**(MIT OR Apache-2.0,只依赖 `gpui` 和 `alacritty_terminal`):

| 层 | 谁做 |
|---|---|
| 终端协议、字符网格、回滚、PTY | `alacritty_terminal` |
| PTY 事件接进 GPUI、回答终端查询、输入 / 粘贴 / 选区 / 尺寸 | `gpui-term/terminal.rs` |
| 绘制(背景块合并、按单元格宽排字、宽字符、光标、输入法) | `gpui-term/element.rs` |
| 键盘、鼠标、剪贴板 | `gpui-term/view.rs`、`keys.rs`(纯函数,有测试) |
| 把看不见的终端的老回滚冻成紧凑格式 | `gpui-term/frozen.rs`(纯函数,有测试) |
| 终端尺寸归电脑还是手机 | `gpui-term/size_owner.rs`(状态机,有测试)→ `Terminal::{remote_resize, remote_release, desktop_claim}`;见 [mobile.zh-CN.md](mobile.zh-CN.md) |
| 每个 worktree 的终端、怎么起、配色跟主题 | gtree 的 `views/ai_terminal.rs` |

- **回滚内存**:alacritty 每格 24 字节、一行按整行宽分配(100 列 × 1 万行 ≈ 24MB)。60 秒没被布局的终端,在 30 秒一次的定时里把最近 1000 行之外的老回滚打包进 `Frozen`(约原来的 1/7–1/10),布局、改尺寸、翻动、搜索、选区、时间线第一次同步之前再还原。冻结会让「回滚 + 屏幕」的下标整体挪动(`Frozen::head`、`Timeline::sync_head` 跟着走)。新加读历史的 `&mut self` 方法先 `thaw()`;`Terminal::text()` 不含冻着的行。备用屏时不冻。
- 程序会**查询**颜色(OSC 11)和尺寸 / 光标位置;`PtyWrite` / `ColorRequest` / `TextAreaSizeRequest` 必须写回,否则 Claude Code 猜错深浅主题。`min_contrast` 3:1 让写死的颜色也看得清。
- `alacritty_terminal` 不设 `TERM`,从 Finder 起的 App 没有 `LANG`,gtree 两个都补上。
- agent 用 `$SHELL -lic '<agent 命令>; exec $SHELL -l'` 起(交互 + 登录,PATH 才完整),命令由各家 `AgentProvider::spawn_command` 给出。
- 从某个 Claude Code 会话里启动 gtree 时,`main.rs` 清掉继承来的会话标记和 `ANTHROPIC_*` 变量(`forget_parent_claude_session`),否则子会话不保存记录或用了过期的认证。
- 改尺寸防抖(`resize_settled`:第一次立刻发,之后停 150ms 再发最后一次);拖分隔条用 `hold_resize`。
- 关终端:记下进程树 → SIGTERM → 3 秒后 SIGKILL → 都没了**才**关 PTY(先关 PTY 会让 shell 和 agent 互等卡死)。
- key context 是 `"Terminal"`,gtree 的 `ctrl-p` / `ctrl-f` 和 gpui-component 的 `tab` 在这里绑成 `NoAction`。
- 替用户往终端里打字一律走 `RootView::say_to_tab`(`views/say.rs`),见「手机对话视图」。

## 历史会话(core/claude_sessions.rs、state/history.rs)

回答「这个仓库以前有过哪些 agent 会话」。三家的数据源:

- Claude Code:`~/.claude/projects/<启动目录编码>/<sessionId>.jsonl`(`$CLAUDE_CONFIG_DIR` 优先)。
- Codex:`$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*.jsonl`(默认 `~/.codex`),会话名取 `session_index.jsonl`。
- Antigravity:`~/.gemini/{antigravity-cli,antigravity,antigravity-ide}/brain/<conv-id>/.system_generated/logs/transcript.jsonl`,提问记录在同目录的 `history.jsonl`。

全部只读,gtree 从不往这些目录写。

- **按每条记录的 `cwd` 归属**,不按文件夹名(文件夹是启动目录,名字也反推不出路径)。扫全部文件夹,`sessions_under(roots)` 按路径分量过滤。每个文件记着自己是哪家的(`Agent`),摘要和搜索命中都带上它。
- **增量**:每个文件记已解析到的字节偏移(总在换行符之后),末尾没写完的半行留到下次。文件变短 = 被重写 → 从头解析。
- **只展开要用的字段**:`message` / `attachment` 先留成 `RawValue`,可能是真人提问的才展开。
- **磁盘缓存**(`with_cache`,`~/.gtree/session-index.json`,0600):按文件成对存(偏移, 聚合),缓存旧了也只是多补读几行。改了 `ingest*` 的输出就把 `CACHE_VERSION` 加一。`refresh` 自己不写;`state/history.rs` 在后台保存(最多 60 秒一次;临时文件 + 改名)。只收 Claude 的索引(`ask::target_of`、`gtree claude-sessions`)读这份缓存但不写回。
- **一个界面进程一份索引**(`shared_index()`,`OnceLock`),⌘Y 历史和协作视图共用。
- **「真人提问」的判定**(Claude Code):`type=user` 的记录大多是工具结果;`<…>` 开头的是系统包装;agent 干活时插进来的话是 `queued_command` 附件(排除 `origin.kind = task-notification`)。只读 `<文件夹>/<id>.jsonl`,`<id>/subagents/*.jsonl` 归父会话。
- **回放 = 只显示的终端**:`load_transcript` 按文件认出是哪家的格式、还原成对话条目(`core/transcript.rs` 合并内容块、回填工具结果;没等到结果的工具调用标 `Interrupted`),`transcript::to_ansi` 排成和 Claude Code 一样的样子(`❯`、`⏺`、`⎿`、彩色 diff),交给 `gpui_term::Terminal::display` 显示。不能用 `claude --resume`:它只画摘要 + 最后一轮。
- **搜索**:提问和回复原文(不含工具输出 / thinking)连同 jsonl 行号常驻内存。查询是内存子串匹配:多词 AND,用 regex 字面量(`CiTerm`)做 ASCII 不区分大小写,字节偏移能直接映射回原文;中文不用分词。`state/history.rs` 按会话分组。点开结果时在回放里跑 `Terminal::find`,跳到第一处。
- 过时的结果(上一个仓库 / 已改选别的)直接丢弃。
- 命令行:`gtree claude-sessions [--search <q>]`(JSON)。agent 要查过去做过什么,用 MCP 的 `history` / `recall`(读账本里的轮次,见「时间线」)。

## 文件与编辑(core/filetree.rs、views/panes.rs、views/file*.rs)

### 主区域分屏(`views/panes.rs`)

每个 worktree 的主区域是一棵二叉树(`PaneLayout`,`views/panes/layout.rs`,纯数据,有测试):叶子是一块,带一排标签 `Group { tabs: Vec<PaneTab>, active }`,`PaneTab` = `Term(标记)` 或 `Doc(DocItem)`(文件 / 未提交改动 / 某一轮);内部节点是带比例的 `Row` / `Col`。最多 `MAX_PANES`(4)块。按 worktree 存在 `RootView::main_layouts`。

- **终端归 `WtTerminals` 所有,块里只记 id。** `sync_panes` 每帧对齐,让 `WtTerminals.active` 和焦点块双向同步(`synced_term` 记上一帧对上的)。切到某个终端用 `reveal_term`。
- **文件标签**:每个标签一份视图状态 `FileTab`(`views/file_tab.rs`,按 `(worktree, 块 id, 相对路径)` 记在 `RootView::file_tabs`:自己的 `EditorState`、预览开关、看图缩放、PDF 页、待选中的位置)。内容是共享的 `FileBuffer` Entity(`state/file_buffer.rs`,按 `(worktree, 相对路径)`):`base`、`text`、`version`、`edit_gen` + `last_editor`、`edited`、`note`。一个 `EditorState` 只能画在一处,所以同一文件开在两块 / 两个窗口里 = 一份 buffer、多个编辑器;别的编辑器用 `diff_span` + `replace` 把改动拉过去(光标、滚动、撤销都保留),只有磁盘重读(`version` 变了)才 `set_value`。
- 「未提交改动」「某一轮详情」整个布局里各最多一个(`PaneTab::unique`)。标签挪块时状态跟着挪(`move_file_tab`);布局里没有了的标签由 `gc_file_tabs` 收掉。
- **打开到哪**(`PaneLayout::open_doc`):焦点块里已有这个标签 → 焦点块正显示文档就放进去 → 最近用过的文档块(`doc_pane`)→ 往右分出一块。「当前文件」(`current_doc` / `current_file_key`)决定 ⌘S、⌘F、⌘G、跳到定义、文件历史和前进后退。
- **没存的修改**:关标签 / 收起块都走 `change_layout_guarded`,先在副本上模拟,找出会失去最后一个视图的已编辑 buffer(`unsaved_lost`);选「保存」会在关之前同步写完。
- **拖放**:载荷 `PaneTabDrag` / `FileRowDrag`。`on_drag_move` 会发给所有监听这个类型的元素,先判 `ev.bounds.contains(position)`;`drop_hint` 只在变化时更新,没有拖动时在 render 里清掉。
- **持久化**:`~/.gtree/layouts.json` 的 `main_layouts` 键(`{ worktree 路径: PaneLayout }`),变了才写,`--snapshot` 实例不写。`PaneLayout::restored` 去掉终端标签和已不存在的 worktree,最多留 50 条。
- **在新窗口打开**(`views/file_window.rs`):自己一份 `EditorState`、共用同一个 `FileBuffer`;回到前台时重读(有没存的修改时不重读)。⌘W 由窗口自己处理(`track_focus` + `CloseActive`),app.rs 里有全局 `CloseActive` 兜底(`is_file_window`)。

### 编辑与保存

编辑器是 gpui-component 的代码编辑器(`EditorState` + `Editor`:行号、tree-sitter 高亮、折叠、查找)。保存走 `filetree::write_text_if_unchanged`:磁盘上已不是 `base`(agent 改过)就不写,交给用户选 —— agent 时刻在改同一批文件。原地写(不走 rename),保住可执行位。`set_value` 不发 `InputEvent::Change`,只有键入 / `insert` / `replace` 发。代码默认不换行、Markdown 换行(⌥Z 按标签切换)。横向滚动宽度按显示宽度算,靠 `vendor/gpui-base` 的补丁;远处跳转后的横向跟随见 `file_tab::follow_caret_x`。

### 文件树

- **清单取自 git,不遍历文件系统**:`git ls-files`(已跟踪)+ `--others`(未跟踪,逐个文件)+ `--others --ignored --directory`(被忽略的,整个被忽略的目录只报一行)。被忽略的目录(`target`、`node_modules`)是**懒目录**,展开时才读一层(`filetree::list_dir` + `splice`)。工作区里删掉的已跟踪文件按 status 的 `D` 去掉。`.DS_Store` / `Thumbs.db` 不显示。
- **扁平数组 + depth**,不用嵌套结构(`uniform_list` 要等高行;折叠只是过滤)。按路径逐段排序,目录在前。
- **状态上卷**:目录显示子孙里最值得注意的状态(冲突 > 已修改 > 已暂存 > 未跟踪)和重叠标记。
- 首次只展开顶层;之后用户的展开 / 折叠在刷新后保留。
- **写操作**(新建 / 重命名 / 移动 / 删除):磁盘那一步在 `core::fs_ops`(路径一律相对 worktree 根,先过 `safe_rel`:不许绝对路径、`..`、空段;不覆盖)。删除经 `trash.rs` 移到废纸篓(`NSFileManager trashItemAtURL`,不要额外权限),不可用时确认后永久删除。`WorkspaceState::fs_op` 在后台做完再 `reload_status`;改名时同步更新标签路径(`PaneLayout::rename_files`)、`file_tabs` / `file_buffers` 的键、`FileBuffer::renamed`、高亮语言和文件窗口。
- **普通文件夹**(还不是 git 仓库):`WorkspaceState.is_git` 每次刷新重算;worktree 列表是 `worktree::plain_folder(root)`,文件树走 `filetree::scan_plain`。只有仓库才有的那套(账本、git 签名、自动拉取、队友)在 `start_git` 里启动,`git init` 之后也会补跑。

### 编辑器的 git 改动标记与按块暂存

- **改动竖条**(`views/git_gutter.rs`):`FileBuffer` 记着 HEAD 里的内容(`diff::head_text`)和相对它的 `line_hunks`,编辑后防抖 300ms 在后台重算。竖条由排在 `Editor` **后面**的 canvas 画(这样量到的是这一帧的排版),用 `range_to_bounds` 定位,`with_content_mask` 裁剪。别用文字装饰 —— 会和语法高亮合并、把高亮弄没。「撤销这一块」用 `diff::revert_hunk`(可撤销)。
- **按块暂存**(`gtree_core::hunk`、`views/diff_view.rs`):`diff::compute_worktree_diff` 用 `git status --porcelain=v2 -z --no-renames -uall` 列文件,算出已暂存(HEAD → index)和未暂存(index → 工作区)两份。操作走 `start_hunk_op` → `run_hunk_op`;后台的 `hunk::apply_hunk` **重新读两边、用同一个 `line_hunks` 重算,找到完全相同的那块才做**(否则 `HunkError::Changed`)。它按原始字节拼出只含这一块的补丁(上下文 ≤3 行,不越过相邻块,需要时写 `\ No newline at end of file`),再跑 `git apply --cached` / `--cached -R` / `-R`。行按 `\n` 切、带着换行符,和 `line_hunks` 一致。

### 跳到定义(`core/symbols.rs`、`views/code_nav.rs`)

不接语言服务:每个 worktree 一份「名字 → 定义」索引,文件清单来自 `git ls-files`,每种语言一个只抓定义的 tree-sitter 查询,按 mtime 在后台拷贝上增量刷新。当前文件按编辑器里的内容现解析。排序:同文件 > import / `use` / `from` 行或光标前限定符里提到的模块 > 同目录 > 目录离得近;分不出高下就弹选择框。编辑器的 `DefinitionProvider` 负责 ⌘ 悬停 / ⌘ 点击 / F12,但跳转由 gtree 接管(`show_document`,目标编码成 `gtree:def/<n>`,因为编辑器正在 update,要 `window.defer`)。编辑器自带的 ⌘ 点击滚过一屏后失灵,所以外层的 `FileEditor` 另接 ⌘ 点击(`cmd_click_definition`,用 `NavCtx.jumped_at` 去重)和 ⌘ 悬停下划线(`cmd_hover_definition`、`code_nav::offset_at`)。

### 终端里的图片

gpui-term 提供额外链接规则(`Terminal::set_link_patterns`)、⌘ 点击处理(`TerminalView::set_link_handler`)和链接过滤(`set_link_filter`,不存在的 `文件:行` 既不画下划线、也不交给浏览器)。gtree 加了图片路径和 `[Image #N]` 两条:后者按标签的会话 id 解析成 Claude Code 的 `/tmp/claude-<uid>/<目录>/<会话>/images/N.png`;它的存放方式变了就退回「找不到」。

## 界面多语言(i18n/ + prefs.rs)

English / 日本語 / 中文。

- `crates/gtree-ui/src/i18n/`:一个界面区域一个文件,里面一个结构体(一条文案一个字段)加 `EN` / `JA` / `ZH` 三个 const,在 `mod.rs` 拼成 `Strings`。**漏翻一条 = 少一个字段 = 编译错误。** 带参数的文案是 `fn(..) -> String` 字段。`GitOp` 的名字每种语言一个穷尽的 `match`。
- 取文案:`crate::i18n::t().graph.copy_hash`。当前语言放在原子变量里、不挂在 `App` 上,后台线程和没有窗口的子命令也能用。
- 默认语言:`GTREE_LANG=en|ja|zh` > `~/.gtree/settings.json` 的 `language` > macOS 首选语言(`ja*` / `zh*` / 其余英文)。
- `prefs.rs`:整份 JSON 读出、改、写回(临时文件 + 改名),不认识的键原样保留,失败静默回退。
- 切换(`i18n::set_language`):改原子变量、写设置、重设菜单栏(`app::install_menu_bar`)、`cx.refresh_windows()`。`InputState` 的占位文字由 `RootView::sync_placeholders` 重设。
- gtree-core / gtree-net 冒上来的写死中文在界面层映射(`i18n::core_message`、`i18n::agent_detail`、`Network::via`),认不出的原样显示。
- 不翻译:日志、注释、测试、账本记录、git 输出、命令行输出。
- **发给 agent 的文字**(撞车提醒、会话开头的上下文、留言、MCP 说明 / 返回、「问」的提示词)不走 `t()`:gtree-net 里写中英两份,用 `gtree_net::tr(中, 英)` 选,开关是进程级的 `gtree_net::set_english`(中文界面 → 中文,其余英文)。按文字内容做判断的地方两种都要认(如 `guard::is_auto` 里的 `[自动]` / `[auto]`)。
- 加新文案:在对应区域的结构体里加字段、三个 const 都写;英文按 macOS HIG(菜单 Title Case、按钮 sentence case)。

## 首次启动引导(views/onboarding.rs、clip_player.rs、backdrop.rs)

- 状态是 Global(`Onboarding`),和 `SettingsPanel` 一样 —— 设置面板和更新检查手里没有 RootView 也要用它。
- 生命周期:`init_first_run` 在**建窗之前**判定(`decide` 是纯函数,有测试),因为打开仓库会写 `recent.json`。`start_pending` 等 250ms 后截窗口(`capture::own_window_rgba`,缩小),在后台模糊(`backdrop::looks_usable` 挡掉空白 / 白图,比如锁屏时)。完全盖住时(`covers_main`),RootView 的 render 只返回背板 + 卡片,不建主界面。`close` 写 `"onboarding": 1` 并释放纹理。
- 动画用阻尼插值(k=0.22、16ms、ε=0.004)。
- `ClipPlayer`(独立 Entity)在后台**一次解一帧**动画 WebP,换下的帧 `drop_image`;直接 `img()` 动图会把所有帧解进内存、并每帧重画整个窗口。只在窗口激活时播放。
- `cx.reduce_motion()` 在 macOS 上永远是 false,gtree 自己读 `NSWorkspace.accessibilityDisplayShouldReduceMotion`。
- 资源:`assets/onboarding/*.webp`,由 build.rs 内嵌成 `onboarding_clip(name)`。

## 自动更新(updater.rs + app.rs)

只有正式版检查(bundle id `com.dobbylab.gtree`、从 `.app` 启动);开发版和 `cargo run` 从不检查。

- 启动 10 秒后、之后每 6 小时拉 `latest.json` 清单(先走下载中转,失败再直连 GitHub Release 的 `releases/latest/download/latest.json`)。走中转的请求带匿名统计头(`telemetry.rs`:随机设备 id、版本、架构、macOS 版本),只在首启告知卡片(`views/privacy_card.rs`)显示过之后才带;`GTREE_NO_TELEMETRY=1` 或 `~/.gtree/telemetry-off` 关闭。
- 版本号 `x.y.z` 比 `CARGO_PKG_VERSION` 新就显示更新卡片(`views/update_card.rs`,全局 `UpdateState`)。
- 安装:在 `.app` **同级**建临时目录(同卷,`rename` 才原子)→ curl → sha256 校验 → `ditto -x` → 核对 bundle id 和版本 → 新旧包互换(失败就还原)→ 起一个 `sh` 等本进程退出后 `open` 新包;`cx.quit()`。
- 只用系统工具(不引入 HTTP / TLS / zip 库)。`GTREE_UPDATE_URL` 改清单地址(测试用 `file://`);`GTREE_NO_UPDATE=1` 关掉。
- App 转移(从带隔离属性的下载位置直接运行)会让包只读;`updater::install` 认出这种情况并提示用户挪动 App。任何「记下 gtree 自己位置」的逻辑都要跳过转移路径。

## Agent 协作网络(gtree-net + state/network.rs + views/network.rs)

设计见 [agent-network.zh-CN.md](agent-network.zh-CN.md),agent 抽象见 [agent-provider-framework.zh-CN.md](agent-provider-framework.zh-CN.md)。

- **账本** `~/.gtree/gtree.db`(`GTREE_DB` 可改)。写入方:界面(项目、从界面发起的问 / 委派)、hook 进程(`gtree agent-event` 的事件流水)、MCP 服务(看 / 问的往来)。WAL + busy_timeout,短事务。项目根归一到主仓库(`Ledger::upsert_project`)。
- **清理**(`Ledger::prune_old`,由 `memory::prune` 调,一天最多一次,时间戳 `~/.gtree/last-prune`):事件 30 天、改文件记录 7 天、往来 90 天;带分身 id 的「问」一直留。空页超过两成才 `VACUUM`。
- **变化签名**(`Ledger::signature`):触发器在每次变化时给 `meta.links_rev` / `meta.tasks_rev` 加一,界面只查一行。
- **系统通知与 Dock 角标**(`notify.rs`、`views/agent_watch.rs`):2 秒一轮的 `agent_watch` 在新出现「在等你」时发通知(第一轮不发、你正看着不发、同一 worktree 10 秒内不连发),并算待处理数(在等你 + 没点「知道了」的出错)。从 `.app` 启动时用 `UNUserNotificationCenter`(id `wait:<worktree>`,点击经 `PENDING_JUMP` 跳转);裸二进制没有 bundle id,退回 osascript。**只有界面发通知**,全局 hook 从不发。
- **设置面板**(`views/settings/`):Global `SettingsPanel`,由 RootView 画在最上层。`mod.rs` 是外壳(分类、可搜索项、动画、按键拦截),`pages.rs` 按分类产出 `Block`(块下标 = 滚动下标),`search.rs` 是纯函数。文案在 `i18n/settings_nav.rs`。
- **协作视图**:可见时每 3 秒刷新。两步加载:`load()`(git + agent 状态 + 账本里的依赖和往来),再 `enrich()`(重扫依赖、刷新会话索引,算出「哪些 worktree 能问」)。渲染不做 IO —— 路径在刷新时规范化一次存进 `NetworkState::canon`(`PathCanon::same`);render 里别调 `look::same_path`。各项目的 worktree 列表按 `.git` 签名缓存(`look::worktrees_cached`,60 秒兜底)。
- **「还没送到」的留话**:留话按会话 id 投递;凡是要报「还没送到」的,先看收件会话还在不在(`NetworkState::live_sessions`)。发新的自动「做完了」前,先删掉同一对之间没送到的旧通知(`Ledger::drop_pending_turn_done`)。

### Agent 集成的安装(通用约定)

Claude Code(`claude_integration.rs`)、Codex(`codex_integration.rs`)、Antigravity(`antigravity_integration.rs`)都实现 `agent_providers::AgentIntegration`;新接的 agent 照同一套约定。

- **fail-open,由脚本层保证。** hook 在任何情况下都不能影响 agent。各家各事件的合格放行响应不同,定义在 `gtree_core::hook_adapter::Contract`(`HookAdapter::contract`;有测试保证任何回复都合契约):

  | agent | 事件 | 放行响应 | 校验 |
  |---|---|---|---|
  | Claude Code | 全部 | `{}` | 单行 JSON 对象 |
  | Codex | 全部(SessionStart / UserPromptSubmit / PreToolUse / PermissionRequest / PostToolUse / Stop) | `{}` | 单行 JSON 对象 |
  | Antigravity | PreToolUse | **没有中性值,不注册** | `decision` 必填:allow(= 自动批准)/ deny / ask / … |
  | Antigravity | Stop | `{"decision":"stop"}` | `decision` ∈ stop / continue / block |
  | Antigravity | PostToolUse | `{}` | 只认 `{}` |
  | Antigravity | SessionStart / PreInvocation | `{}` | 单行 JSON 对象 |

  放行响应必须是**中性**的(等于 gtree 不在:不批准、不拦、不多问,`Contract::neutral`)。某个事件没有中性值就不注册(`hook_kit::command` 里断言)—— 所以 Antigravity 没有 PreToolUse,改文件改在 PostToolUse 记录。Antigravity 的契约写在它的程序里(`strings ~/.local/bin/agy | grep 'Input/Output Contract'`)。
  三层兜底:① 命令(`hook_kit::command`)脚本不在时读掉 stdin、输出写死的放行响应;② 脚本(`hook_kit::script`)写死「事件 → 放行响应 + 时限」,调 gtree 最多 `超时 − 2` 秒(看门狗 `kill -9`),输出为空 / 多行 / 不是对象 / 缺必填字段一律换成放行响应;stdout 只出一份 JSON、不出 stderr、退出码 0;③ Rust 子命令(`edit-guard` / `session-context` 带 `--agent` / `--event`)解析失败或 panic 时输出 `pass_response`。gtree 被删掉时,固定入口 `~/.gtree/bin/gtree` 静默 `exit 0`,脚本照样放行。
- **只装用户点的那一家。** 连 Claude Code 只装 Claude Code。正式版启动时(`claude_integration::on_launch` → `AgentIntegration::auto_upgrade`)只升级**已经装着**、脚本旧了的集成。
- **尊重手动删除。** 记下装过哪些条目(`known_hooks`,Antigravity 另记 `"mcp"`)。在记录里、却不在 agent 配置里的 = 用户删的:不报「需要修复」,修复 / 升级也不加回来。
- **卸载干净**:只删 gtree 自己的条目(按完整脚本路径认)、认识的脚本文件(目录空了才删)、MCP 注册、`*.gtree.bak` 备份和记录;删空的键一并去掉;gtree 自己建的、删完只剩 `{}` 的文件整个删掉。每家都有「装再卸,语义完全不变」的测试。`uninstall.rs` 遍历所有 provider;`~/.gtree` 和偏好等进程退出后才删(运行中的 gtree 会把它们写回来)。
- 别家配置是坏 JSON → 拒绝改动。改之前先备份成 `*.gtree.bak`。

### Claude Code 集成

`gtree install-claude` / `uninstall-claude` 和设置面板共用 `claude_integration.rs`。安装:往安装目录(默认 `~/.claude/gtree`)写 `agent-hook.sh`、`session-context.sh`、`edit-guard.sh`(`hook_kit` 生成,调 `~/.gtree/bin/gtree`)→ 备份 `~/.claude/settings.json` → 删掉自己的旧条目 → 按 `HOOKS` 表加回开着的条目 → 删掉旧位置的脚本 → `claude mcp add -s user gtree -- <gtree> mcp`。每步返回结构化的 `Report`,文案由调用方翻。

- `HOOKS` 注册的事件:SessionStart(状态 + 上下文)、UserPromptSubmit、PreToolUse(`Edit|Write|MultiEdit|NotebookEdit|Bash|Task` 上报;改文件工具另挂撞车提醒;Bash 另挂一条拦 `git worktree add`、提示复用空闲 worktree,每个会话每个仓库只拦一次;`mcp__gtree__read_message` 另挂一条,让读队友留言原文前弹 Claude Code 自己的确认框)、PostToolUse(Bash)、Notification、Stop、StopFailure、SessionEnd。
- **自己的条目** = 条目里出现装过的任一目录下 gtree 脚本的完整路径 —— 不用目录前缀(用户可能把位置选成 `~/.claude` 本身)。别的工具和用户自己的条目一律不碰。`PreToolUse` 用精确 matcher,不用 `*`。
- **记录**在 `~/.gtree/settings.json` 的 `claude_integration`:`dir`、`past_dirs`、`disabled_hooks`、`installed`、`known_hooks`(新版本加的 hook 显示为 `NewHooks`,启动时自动补装)、`created_settings`。
- **状态**(`status()`,只读几个小文件):已安装 = 有自己的条目;需要更新 = 有关掉的条目 / 有旧位置条目 / 脚本缺失 / 脚本指向的不是固定入口 / 脚本或命令和当前模板不同 / settings 读不了。**改脚本模板 = 所有已安装的人都变「需要更新」**(正式版启动时自动升级)。MCP 单独查(`mcp_status`,慢,放后台)。
- **固定入口 `~/.gtree/bin/gtree`**:一行 `exec` 的小脚本,挪动 `.app` 不会让 hook 失效;程序不在时 `exit 0`。只有正式版在启动时把它改指向自己(`on_launch`),开发版从不碰。转移路径会被跳过。
- **给 agent 的上下文**:SessionStart 跑 `session-context.sh` → `gtree session-context`,注入别处有谁在干活、本项目的依赖(只读状态文件和账本,要远快于 hook 的 5 秒超时)。它还列出**可复用的 worktree**(`look::reusable_note`、`worktree::reusable`):已合并进主分支、没有未提交改动、没有会话在用 / 2 小时内 HEAD 没动过、不在临时目录里,附 `git switch -c <新分支> origin/<主分支>` 的提示。「合没合」读界面写的文件(`<git common dir>/gtree/merged-branches` 和 `mr-merged-branches`),读不到只做一次 `merge-base --is-ancestor` —— hook 里绝不试合并。

### 撞车提醒与 agent 之间留话(`gtree-net/guard.rs`、`gtree edit-guard`)

- `agent-event` 把改文件的工具调用记进账本 `edits` 表(会话、worktree、相对路径)。另一条只匹配改文件工具的 PreToolUse hook 查:同一 worktree 里别的**还活着**的会话 30 分钟内、且在「我上次改它之后」改过这个文件 → 返回 `additionalContext`(不带 `permissionDecision`:从不拦、不弹框)。各家的挂法:Claude Code 是 Edit / Write 类工具,Codex 是 `apply_patch`(路径从补丁里解析,`agent::patch_files`),Antigravity 没有 PreToolUse,改文件在 PostToolUse 事后记录,提醒和留话在 PreInvocation 注入。
- **Bash 改的文件**(Claude Code、Codex):PreToolUse(Bash)把开跑时间(毫秒)存进 `~/.gtree/bash/<会话>`;PostToolUse 跑 `git status --porcelain -z`,认领晚于这个时间修改的未提交文件。Antigravity 的 `run_command` 没有开跑时间,改了哪些文件认不出来。
- **留话**(MCP `tell`):在 `links` 里记一条 action = tell、status = pending。`edit-guard` 在收件方的 PreToolUse(改文件)/ PostToolUse(Bash)/ UserPromptSubmit(Antigravity 是 PreInvocation)时经 `additionalContext` 送达并标 done;Stop 时有人在等回话,就返回 `decision: block` 带上留言。自动通知(`[auto]` / `[自动]`)只送不拦。
- `record_and_notify`:文件被别人改了的那个会话也会收到一条自动通知。`guard::on_stop`:Stop 时,30 分钟内互相留过话的会话会收到「我这一轮做完了,改过 …」。Bash 报错里提到别的活会话改到一半的文件时,提示用 `tell` 告诉它。
- `who_touches` 列出按会话的改动(近 2 小时);会话之间用 id 前 8 位互相称呼(`guard::short`)。

### Codex 集成(`codex_integration.rs`)

- hook 格式和 Claude Code 兼容;脚本放在 `~/.codex/gtree/`,`agent-event` 带 `--agent codex`。装进全局 `$CODEX_HOME/hooks.json`(默认 `~/.codex`;仓库级配置不生效,`codex exec` 不跑 hook)。每条命令包一层「脚本在才跑,否则回 `{}`」。注册:SessionStart(状态 + 上下文)、UserPromptSubmit、PreToolUse(`Bash|apply_patch|request_user_input`;`apply_patch` 另挂撞车提醒)、PermissionRequest、PostToolUse(Bash)、Stop。
- **信任走 Codex 自己的 app-server**:`codex app-server` → `initialize` → `hooks/list`(拿 key、`currentHash`、`trustStatus`)→ `config/batchWrite` upsert `hooks.state` → 再 `hooks/list` 核对全是 trusted(约 2 秒)。失败才退回自己算哈希、改 `config.toml`(`[hooks.state."<路径>:<事件>:<组>:<handler>"]`,sha256 取按键排序的 JSON)。信任按位置记:我们的组原地替换、新的追加末尾;删掉我们的组导致别人挪位置时,把它们的信任状态搬过去(`others_moved` + `rename_state_blocks`)。
- 在 gtree 里打开的仓库会写成 Codex 受信任项目(`trust_project`)。PreToolUse 的 `request_user_input` 算「在等你」。没有 Notification(等审批 = PermissionRequest),不装 SessionEnd。MCP 子进程沿进程链找到 codex 进程来认会话(`mcp::session_by_agent_pid`)。Stop 的 `last_assistant_message` 就是这一轮的摘要。

### Antigravity 集成(`antigravity_integration.rs`)

- hook 装进 `~/.gemini/config/hooks.json`(`GTREE_AGY_CONFIG_DIR` 可改),只读写顶层键 `"gtree"`;MCP 注册进同目录 `mcp_config.json` 的 `mcpServers["gtree"]`(带 `GTREE_AGENT=antigravity`)。脚本放在 `~/.gemini/config/gtree/`。
- 注册:SessionStart(状态 + 上下文)、PreInvocation(状态 + 撞车提醒 / 留话)、PostToolUse(`edit_file|write_file|run_command`,只上报,输出恒为 `{}`)、Stop(状态 + 等回话时拦一下)。
- 代价:不挂 PreToolUse(见上面的契约表),所以 `run_command` 改了哪些文件、agy 的 `ask_question`(「在问你」)都认不出来。
- 标签名和会话恢复靠它自己的提问记录(`history.jsonl`,`AgentProvider::prompt_log`),因为终端标题里没有会话信息。

### 问

`ask::target_of` 先用 hook 状态里的会话 id,没有再查会话索引。目前只能问 **Claude Code** 的会话(`claude -p --resume <会话> --fork-session`)。分身在对方的工作目录里跑,带 `GTREE_FORK=1`:它的 MCP 拒绝再去问别人,它的 hook 事件一律忽略(否则会盖掉对方 worktree 的状态)。分身会话 id 记进账本,历史列表据此藏起来。

## 内置 iOS 模拟器(crates/gtree-sim + gtree-net sim_*.rs + views/sim_*.rs)

agent 调 MCP 工具(`sim_open`、`sim_list_devices`、`sim_tap`、`sim_swipe`、`sim_type`、`sim_button`、`sim_screenshot`、`sim_install`、`sim_launch`、`sim_terminate`、`sim_open_url`、`sim_shutdown`、`sim_build`、`sim_describe_ui`、`sim_wait_visible`、`sim_wait_idle`、`sim_logs`、`sim_crashes`、`sim_app_data`);gtree 打开这条 worktree 专属的模拟器,在右面板「模拟器」标签里实时显示,用户也能直接点、拖。

- **不自己实现模拟器**:设备是 Xcode 的模拟器(CoreSimulator)。gtree 读主屏的 IOSurface(`descriptor.framebufferSurface`),经 SimulatorKit 的 Indigo HID(`SimDeviceLegacyHIDClient`)发触摸 / 按键 —— **不要任何 macOS 权限**,也不用开 Simulator.app。私有接口先 `respondsToSelector` 兜底,ObjC 异常用 `objc2::exception::catch` 接住。设备 IO 端口是跨进程代理,所以 `objc.rs` 用手写转型的 `objc_msgSend`、不用 `msg_send!`;block 要带签名(`RcBlock::with_encoding`)。
- **归属**:设备名 `gtree · <项目>/<worktree> · <机型>`(需要时再带 ` · iOS x.y`),登记在 `~/.gtree/sim/`。只动登记过、名字仍以 `gtree · ` 开头的设备;改了名 = 用户接管。`~/.gtree/sim/.lock`(flock)防止重复创建。
- **自己的设备组** `~/.gtree/sim/devices`(`<GTREE_SIM_DIR>/devices`),Simulator.app 不会给它们弹窗口。每个 simctl 调用都要 `--set`(用 `simctl::run`);私有框架找设备用 `deviceSetWithPath:error:`。xcodebuild 不认这些设备,所以编译用通用目的地。清理:`xcrun simctl --set ~/.gtree/sim/devices delete all`,再删 `~/.gtree/sim/*.json`。默认设备组里的老设备迁移方式是新建一台接替、旧的只关机不删(`registry::migrate_legacy`)。
- **当前设备与切换**:登记带 `device_type`、`runtime_id`、`selected_at`;`selected_at` 最大的是当前设备(`registry::current_of` / `for_workdir`)。切换(`sim_tools::switch` / `switch_device`)从 `simctl::catalog` 解析机型 / 运行时,复用或新建这一款(`registry::ensure_variant`),选成当前,并关掉原来的当前设备(要在建新设备**之前**确定是哪台)。
- **暂时用不了的机型**(`gtree_sim::models`):`classify`(纯函数,有测试)把 iPhone / iPad 分成可用的和 `unusable`,带 `Blocked` 原因:`NeedXcode`、`NeedRuntime`、`BrokenRuntime`、`NeedOldRuntime`。`models.rs` 里的 `NEWER_MODELS` 表在 Apple 每出新设备 / 新 Xcode 时更新,注释里附 Apple 官方来源;查不到就不写版本。下载运行时(`gtree_sim::download`)在自己的进程组里跑 `xcodebuild -downloadPlatform iOS` 并解析进度;测试用 `GTREE_SIM_DOWNLOAD_CMD` 换成假脚本,`GTREE_DEBUG_SIM_RUNTIMES` 伪造运行时表。
- **上限**:同时最多开 3 台 gtree 设备(`registry::MAX_BOOTED`),超了关掉最久没用的。
- **进程分工**:每个 MCP 进程自己调私有框架;界面进程读画面、发鼠标触摸。两者只经登记表通信(`show_at` 请界面显示面板;`RootView::start_sim_watch` 按 `sim_poll_plan` 轮询)。界面没开时工具照常可用。
- **坐标是「点」**(如 393×852),截图像素 = `sim_tap` 坐标。动作工具先等画面开始变(≤0.6 秒),再等稳定(seed 300ms 不变,总共 ≤2.5 秒)后附截图。
- **输入文字**走 `simctl pbcopy` + ⌘V(逐键输入会被输入法卡在组字状态)。
- **无障碍树**(`gtree_sim::ax`、`ax_read.rs`;MCP 侧 `sim_ui.rs`):`AXPTranslator` 把 App 的元素翻译成懒取的 `AXPMacPlatformElement`;每读一个属性就回调运行时注册的代理类(`GtreeAXBridgeDelegate`),代理转给 `-[SimDevice sendAccessibilityRequestAsync:…]` 并阻塞等待(≤3 秒)。读取绝不能在主线程,并由进程级的锁串行;每个翻译对象都要 `setBridgeDelegateToken:`(UDID)。`sim_tap` 可以按文字 / id / 角色(+ 序号)选元素,找不到给相似候选;按元素点之前、`sim_wait_visible` 之后都先等转场结束(转场中途 UIKit 不认点击)。
- **实时画面**(`SimScreen`,独立 Entity):后台 16ms 节拍查 IOSurface 的 seed,变了才拷一帧(memcpy 前后 seed 一致才算),盒式缩小到 ≥560 宽,交出 BGRA `RenderImage`、旧的 `drop_image`。2 秒没变化降到 10Hz。Mac 键盘:功能键在 `on_key_down` 里转成 HID;普通字符走 `EntityInputHandler`,输入法才能用。
- **`sim_build`**:在 worktree 根目录或下一层找 `.xcworkspace` / `.xcodeproj`,用 `xcodebuild -list -json` 选 scheme,然后 `xcodebuild -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' -derivedDataPath <dd> COMPILER_INDEX_STORE_ENABLE=NO ARCHS=<本机> ONLY_ACTIVE_ARCH=YES build`(工程排除了本机架构时去掉 `ARCHS` 重编)。derived data 在 `~/Library/Caches/gtree/build/<worktree>-<hash>`(`GTREE_SIM_BUILD_DIR`)。启动设备并行进行。失败只返回带上下文的 `error:` 行(≤60 行)和完整日志路径;成功则装上、启动、显示、截图。
- **能不能装**(`build::inspect_app`):`CFBundleSupportedPlatforms` 要含 `iPhoneSimulator`,Mach-O `LC_BUILD_VERSION` 平台要是 7;.ipa / 真机版 / Mac 版给出明确原因。`sim_install`、`sim_build` 和拖放安装(`views/sim_drop.rs`,平时 `opacity(0)`、`drag_over::<ExternalPaths>` 时显出的一层)共用。
- **日志、崩溃、App 数据**(`gtree_sim::{applog, crash, appdata}`、`gtree-net/sim_inspect.rs`),都只返回最近、有用的部分:
  - stdout / stderr:`simctl::launch` 加 `--stdout/--stderr=<GTREE_SIM_DIR>/logs/<udid>/<bundle id>.log`(上一次的挪成 `.prev.log`),并设 `SIMCTL_CHILD_NSUnbufferedIO=YES`。模拟器把 `/tmp` 映射进设备的 `data/tmp`(`applog::host_view`)。
  - 统一日志:`simctl spawn <udid> log show … --style ndjson --predicate …`,只留 App 自己的代码、NSLog、Swift 运行时、非 Apple 的 subsystem 和相关的 fault。
  - 崩溃报告:`~/Library/Logs/DiagnosticReports/*.ips`(`GTREE_CRASH_DIR`),`platform == 7`,按 `coalitionName` 认是哪台设备;精简成异常、原因、前 15 帧和那次运行最后几行 stdout / stderr。最多等 20 秒,等一份比这次启动新的报告。
  - 「App 好像崩了」:启动的进程号记进登记表,动作前后用 `proc_pidpath` 检查。
  - App 数据(只读):容器目录树、plist 经 `plutil`、sqlite 只读连接(只许单条 SELECT,`sqlite3_stmt_readonly`)、文本分页。所有路径过 `appdata::confine`。
- 非 macOS:`display` / `hid` 整个 cfg 掉;`gtree_sim::supported()` 为假时 MCP 不列模拟器工具、界面没有这个标签。

## 手机远程

产品与协议见 [mobile.zh-CN.md](mobile.zh-CN.md)。`gtree-remote` 是同步线程(不用 tokio),不认识 GPUI;界面实现 `Host`,用 `Server::set_agents` 推送 agent 状态(三家 agent 都在内)。

### 对话视图(gtree-core/convo.rs → gtree-remote/convo.rs → gtree-ui/remote/convo.rs、views/say.rs)

```
会话记录 jsonl ──gtree_core::convo──▶ ConvoEvent ──remote/convo.rs(读线程)──▶ JSON ──WS /api/convo/<tab>──▶ 手机
  ▲ hook 状态(transcript 路径、标签)      手机的 say / key / img ──▶ remote/convo.rs::handle ──▶ RootView::say_to_tab_with ──▶ 终端
```

对话视图读的是 **Claude Code** 的会话记录(路径校验在 `~/.claude/projects` 下)。

- `gtree_core::convo`:`parse_line`(`type` 白名单)、`Tail`(按字节偏移增量读;文件变短 → `epoch + 1`)、`start_of_turns_before`(按 64KB 块往回扫)、`skills`。
- `gtree-remote::convo`:消息格式、游标、分块图片上传(`ImgUpload`,≤8MB)。
- `gtree-ui/remote/convo.rs`:每个被看着的标签一个 `Sess`,**读文件在它自己的线程里**;界面线程负责找到会话记录、合并状态、处理输入。
- `views/say.rs`:替人往终端里打字的唯一入口(委派、协作视图转交、续接、手机)。规则在 `gate`(纯函数,有测试)+ `gpui_term::prompt::prompt_input`(不算暗淡的建议文字)+ 括号粘贴。图片是把路径括号粘贴进去,Claude Code 会把它变成图片附件。

### 授权提示、推送、设备

- **授权提示**(`cc_prompt`,Claude Code):只在 hook 说 `Waiting` 时解析;只认编号从 1 开始、恰好一项带 `❯` 的菜单。手机发来 `Fingerprint`(问句 / 详情 / 选项的 sha256 前缀);电脑用 `confirm_key` 重新解析,对上了才按键。真实样本在 `cc_prompt_samples/`(Claude Code 升级后用 `capture.py` 重抓)。
- **Web Push**(`push`):VAPID 私钥 `~/.gtree/push-vapid`(0600);RFC 8291 `aes128gcm`;ES256 JWT,12 小时;只发往 Apple / FCM / Mozilla / WNS 的 https 地址;404 / 410 → `PushError::Gone`。订阅存在 `~/.gtree/remote-devices.json` 的 `Device.push`。`/sw.js` 取自 `mobile/prototype/sw.js`。`gtree_remote::notify`(纯逻辑)决定推什么(`waiting_items`、`rpc_cards`),按「卡片 + 开始时刻」去重,跳过前台设备(`Server::foreground`)。推送内容(`notify::payload`)只有标题、固定正文和卡片 id —— 不含命令或问题原文。
- **iOS App 推送**(`apns`):App 经一个无状态的推送转发服务(`push-relay/`,Cloudflare Worker,可自建)。手机向转发服务注册拿票据,交给电脑(`Device.apns`);电脑用 ChaCha20-Poly1305 加密同一份内容,用身份钥匙给请求签名,POST `<relay>/v1/push`;410 → `drop_apns`。转发服务地址必须是 https 且解析到公网地址。测试向量:`push-relay/test/vectors.json`。
- **设备身份**(`ident`、`devices`):端到端通道(`e2e::Channel`)带着握手的 `Binding`;`ident::verify` 验 hello 的 Ed25519 签名(`verify_strict`)、核对承诺、算出这次连接的校验码。设备按 `Claim`(`Signed` / `Unsigned` / `Internal`)查。手机侧:`remote/ident.ts`,钥匙在 `device.ts`。
- **电脑提供的网页**:`remote::web_root()` 用 `GTREE_MOBILE_WEB`(开发)或 `<App>/Contents/Resources/mobile-web`(要有 `index.html`)。`scripts/bundle-macos.sh` 用 `scripts/build-mobile-web.sh` 从同一个提交构建网页,并生成 `.br` / `.gz` 预压缩副本。同一份构建也可以由中继托管;`Tunnel::pages()` 告诉电脑,电脑这时只转发 `/healthz` / `/__e2e__`(`hosted_allows`)。
- **原生 App 外壳**(`mobile/prototype/native`,crate `gtree-native`):给 TSX 导出 `Keychain` 和 `Bonjour` 两个模块;网页上 `available()` 为 false,TS 自动退回。钥匙串:service `com.dobbylab.gtree.pairing`,`AfterFirstUnlockThisDeviceOnly`,不同步;只有连接配置和设备钥匙放在里面(`remote/secure.ts`、`remote/secret.ts`)。
- **局域网发现**:
  ```
  电脑 remote.rs::start ──▶ gtree_remote::mdns::Advert ──▶ gtree_dnssd::Registration
        实例名 = hex(HMAC-SHA256(连接码, "gtree-mdns v1")[..8]),TXT 只有 v=1,只在局域网网卡上广播
  手机 client.ts::discover ──▶ Bonjour.browse(gtree_dnssd::browse)──▶ mdns.ts::routesFromFound(私有 IPv4,≤4 条)
        ──▶ E2EChannel.addFound(只加进这一轮要试的路,不存)
  ```
  发现的地址只是线索,握手和签名照旧。`GTREE_MDNS=0` 关闭,`GTREE_MDNS_LOCAL=1` 只在本机可见(测试用)。向量:`remote/mdns-vectors.json`。

### 进程规则

- **别睡**:每轮 `agent_watch` 末尾,如果远程服务开着且(有手机连着或有 agent 在干活),就持有 IOKit 断言 `PreventUserIdleSystemSleep`(`keep_awake::set`,同 `caffeinate -i`);否则释放。
- **只有主实例开服务**:`remote::start` 要求 `open_request::listening()` 且是正式版包(`updater::release_bundle()`);调试时 `GTREE_REMOTE=1` 强制开(用临时 HOME)。中继的一个通道只留一台电脑,第二个实例会把第一个顶掉。
- **界面线程上的等待都要有上限**:停服务用非阻塞 accept、每 40ms 看一次,最多等 500ms 就分离;隧道的 drop 同样有上限。界面线程上任何 `join` / 阻塞等待都要有时限。
- **请求限制**(`http::read_request`):请求头 + 请求体共 15 秒;非本机 IP 最多 16 条连接。手机网页里的 `message` 监听必须检查 `e.source`。
- **Tailscale 检测**(`gtree-remote/tailscale.rs`、`remote.rs::detect_tailscale`):**绝不执行 Tailscale.app 里的程序**(会把 App 拉起来、连上 VPN)。① `getifaddrs` 找 100.64/10 → `Ready`;② 有地址时才用**独立安装的**命令行(`is_standalone_cli`:`canonicalize` 后不在 `.app` 里、不是 `#!` 包装脚本)跑 `status --json`(3 秒超时)拿 MagicDNS 名字;③ 否则只看 App / 命令行在不在 → `NotLoggedIn` / `NotInstalled`。只在用户选了 Tailscale 或点「重新检测」时跑。`GTREE_TAILSCALE=missing|loggedout|<ip>[,<名字>]` 伪造结果。
- 调试版二进制在 Dock 上挂「DEV」角标(`notify::set_dock_badge`)。

## 交接:换 agent 也不断的任务(core/task.rs、quota.rs + net/handoff.rs + views/handoff_card.rs)

设计见 [handoff.zh-CN.md](handoff.zh-CN.md)。接手方可以是三家中的任何一家。

```
hook(SessionStart / UserPromptSubmit / StopFailure)── gtree agent-event ──▶ handoff::on_hook(同一进程、同一个账本连接)
      会话挂到任务上:第一句真人提问新建 / 环境里有 GTREE_TASK 就挂上去 / --resume 沿用 id;
      被迫停下 → interrupt;再说话 → resume
Stop ── gtree checkpoint(后台)── Ledger::record_turn(turns.task 按会话;时间线记 turn,带结论 + 检查点)

入口:MCP handoff / gtree handoff <agent> / 界面(提示条、标签右键菜单)
  └▶ handoff::resolve_task(显式 id > 调用方的会话 > 这条 worktree 最近的任务)
  └▶ handoff::prepare:原 agent 还在干活 → NeedsStop(MCP 回说明、命令行要 --force、界面放进主按钮);
       否则收集(账本里的轮次、真人提问、会话记录末尾 512KB 里的 TODO 和最后一段正常回复、git diff --stat)→ task::brief(≤6KB)
  └▶ 界面开着:gui_rpc Cmd::Handoff → 决策卡 → spawn_handoff(同一 worktree,首句 = 交接包,环境 GTREE_TASK)→ {tab, agent}
     → 调用方 commit(记 handoff,owner 换成新 agent;会话 id 等它的 SessionStart 来补)
     界面没开:commit 后就地 exec 目标 agent(AgentProvider::exec_argv,不经 shell)
```

- **账本表**:`tasks`(id、workdir、goal、status、owner_agent / owner_session、created / updated、interrupt_kind、resume_at、transcript)、`task_events`(task_id、ts、kind = start / turn / handoff / interrupt / resume / done、agent、session、detail、checkpoint)、`turns.task`。「会话属于哪个任务」= 它在 task_events 里最近的一条(`task_events_session` 索引)。90 天没动静的任务会被清掉。
- **开销**:hook 只在三个低频事件上做事,PreToolUse 不碰;不加轮询和定时器。可用性(`AgentProvider::availability`)只在打开卡片时后台读一次,缓存 60 秒。
- 委派出去的帮手带 `GTREE_TASK_ROLE=assist`,记成 assist 事件,不改 owner(`Ledger::is_helper`)。
- 界面状态是 Global(`HandoffUi`)。MCP 工具:`handoff`(要界面开着;没开时建议用 `gtree handoff`)、`task`(时间线,每页 ≤100 条)。

## 委派与 agent 插件(gtree-net/gui_rpc.rs、orchestrate.rs、plugins.rs + views/gui_rpc.rs)

agent 指挥别的 agent = **基础能力**(gtree 提供)+ **插件**(用基础能力拼出的工作流)。三家 agent 都能被委派,也都能通过同一个 `gtree mcp` 发起委派。

```
agent ──MCP──▶ gtree mcp ──┬─ wait_tab_idle / read_tab_result:只读状态文件 + 会话记录(orchestrate.rs),界面不开也能用
                           ├─ list_tabs / read_tab_screen / open_agent_tab / send_to_tab / request_approval / interrupt_tab
                           │     └─ gui.sock v2:一行 {"v":2,"rpc":Cmd} → 在界面主线程执行 → 一行 Reply
                           │         要用户点的 → Pending{id};界面写 ~/.gtree/rpc/<id>.json,MCP 轮询;Esc → Withdraw
                           └─ 插件工具:/bin/sh <插件>/run.sh(进程组),脚本里用 `gtree call <工具> k=v` 回调
```

- **批准由界面强制**(`views/gui_rpc.rs`):`OpenTab` / `SendInput` 不管调用方怎么说,一律先进待批准列表(Global `RpcState`)并弹卡片;卡片只在发起进程还活着时显示。手机也能批准(`rpc_cards` → `/api/agents` 的 `delegates`;`POST /api/delegate` → `Host::decide_delegate`)。点卡片、⌘↩、手机都经 `RpcState::take`,只有第一个生效(手机收到 409 `gone`)。手机上不提供「总是允许」。
- **找界面**:先 `GTREE_SOCK`(注入内嵌终端),再试正式版 / 开发版的 socket;路径规则 `gui_rpc::socket_for` 两头共用。
- **通道防护**:`~/.gtree` 0700、socket 0600;请求 ≤ `MAX_LINE`(512KB);待批准 id 随机,另带随机 `nonce`,`read_result` 核对;`ReadScreen` 不弹卡片,但调用方必须能从 socket 对端认出是个 agent。
- **认「做完了」**(`orchestrate::wait`):hook 状态 Idle,或 Waiting 且内容是 `IDLE_WAIT_MESSAGE` = 做完;其他 Waiting = 要人处理,立刻返回。「还没开始」和「已经做完」看起来都空闲,所以记下派活时间(`~/.gtree/rpc/kicks/<标签>`,跨进程),之后有过一轮就算做完。Esc 打断不发 Stop,所以 hook 安静 45 秒(`STALE_ASK_SECS`)后去问界面只看标题的状态(`list_tabs` 的 `title_state`)。
- **护栏**(`check_limits`,批准前后各查一次):委派开出的标签 export `GTREE_DELEGATE_DEPTH=<n>`;层数 ≥ `MAX_DEPTH`(2)拒绝。环境变量能被改,所以界面自己推算层数(`LOCAL_PEERPID` → `agent_origin_of` 沿进程链找 claude / codex / agy → hook 状态 → `RpcState.delegated`),取较大者。在干活的委派标签 ≥ `MAX_ACTIVE`(4)时拒绝。
- **账本生命周期**:由 MCP 进程写:`Pending` → `Running` → `Done` / `Failed`(来自 `wait_tab_idle`)或 `Rejected`。发起方没在等时,被委派方后台的 `gtree checkpoint` 发一条自动「做完了 + 结论」(`orchestrate::on_delegated_turn_done`)。所有收尾都走 `Ledger::finish_running_link`(先写的赢)。被关掉的委派标签由 10 秒一次的巡检记成 `Failed`。
- **总是允许**:偏好 `delegate.trusted`,每行「来源项目根 \t 目标项目根」。来源由界面认定(`Peer::of`);认不出来源的一律弹卡片、不给「总是允许」。受信任的 `SendInput` 只对 `RpcState.delegated` 里的标签生效。
- **信任目录提示**:替批准过的新标签回答 Claude Code 的「信任这个目录」时,先把光标挪到「Yes, I trust this folder」—— 默认选项是「No, exit」(`trust_prompt`)。
- **插件**(`plugins.rs`):只从 `~/.gtree/plugins/` 和内置的读(编译进二进制,用到时解压到 `~/.gtree/plugins/.builtin/`);**绝不从仓库里读**。同名用户插件覆盖内置的;名字不能和自带工具重名。参数以 `GTREE_ARG_<大写>` 环境变量给,PATH 最前面是当前这个 gtree。插件目录变了就发 `notifications/tools/list_changed`。

## 从外面打开路径(open_request.rs + cli_install.rs + views/open_paths.rs)

```
gtree <路径>[:行[:列]](main.rs → open_request::run_cli)
    │ 按调用处的 cwd 解析,一行 JSON {"v":1,"open":[{path,line,col}]}
    ▼ Unix socket ~/.gtree/gui.sock(正式版)/ gui-dev.sock(开发版);内嵌终端里优先 $GTREE_SOCK
open_request::serve(界面线程,回 "ok")─────────────────────┐
Finder「打开方式」/ open -a(app.on_open_urls,file:// 网址)─┼─→ async_channel → app::dispatch_open
内嵌终端里 ⌘ 点 path:line:col ─────────────────────────────────────────→ RootView::open_requests
```

- **谁来听**(`should_listen`):调试 / 截图实例不听(`background::enabled()`);`GTREE_LISTEN=1/0` 强制。socket 文件存在且连得上 = 别的实例在听;连不上 = 残留,删掉重建。退出时删除(`cleanup`)。
- **socket 路径**(`socket_for`,服务端客户端共用):`~/.gtree/gui.sock` 超过 Unix socket 上限(104 字节含 NUL)时,改用 `/tmp/gtree-<uid>/<sha256(HOME) 前 8 位>-gui.sock`(固定 `/tmp`、不用 `$TMPDIR`,让 Finder 起的界面和终端里的命令算出同一个);目录必须 0700、归当前用户、不是符号链接。
- **客户端连不上**:`.app` 用 `open -a <bundle>` 拉起;裸二进制起一个脱离终端的进程;每 250ms 重试,最多 30 秒,直到界面回 `ok`。
- **界面这头**(`views/open_paths.rs`):后台找项目根(`discover_workspace_root`,规范化过 —— 同一个仓库可能以 `/tmp/x` 和 `/private/tmp/x` 两种写法进来)和所在 worktree(`worktree_of`);文件夹 → 打开 / 切到项目,文件 → 另外等那条 worktree 真切过去后打开到行列(20 秒超时);不在 git 里的文件用文件窗口打开。
- **PATH**:内嵌终端前置 `~/.gtree/bin` 并设 `GTREE_SOCK`。系统终端靠 `cli_install.rs`(`gtree install-cli --auto`,以及正式版首次启动时的 `cli_install::auto_install`,记成 `cli_auto_installed`):在 `/opt/homebrew/bin`、`/usr/local/bin`、`~/.local/bin`、`~/bin` 里找第一个在**登录 shell 的** PATH 上(`cli_install::login_path`)、名字空着、可写的目录建软链;都不行就往 shell 配置末尾加一行带标记的 PATH(绝不新建 `~/.bash_profile`)。卸载只删自己的软链和带标记的行。测试必须设 `GTREE_CLI_BIN_DIR` 和临时 HOME。
- **终端链接**:`FILE_POS_PATTERN`(要有扩展名,可带 `:行:列`)加上 `set_link_filter` 要求文件真的存在。

## 时间线、快照、AI 标注

- **时间线**(取代快照):agent 的每一轮是账本 `turns` 表里的一行;改动作为检查点存在 `refs/gtree/agent/<会话>`(见 [agent-network.zh-CN.md](agent-network.zh-CN.md))。界面读 `turns_for_workdir`;选中一轮时算 `<检查点>^..<检查点>` 的 tree diff(`compute_ref_diff`)放进 `snap_files`,复用 Diff 的列表和内容区。检查点的父提交取(这个 worktree 最近的检查点、本会话上一个检查点、HEAD)里第一个以当前 HEAD 为祖先的,所以新会话的第一轮不会把上个会话没提交的改动算成自己的。恢复(`memory::restore`)只写回这一轮动过的文件,不碰暂存区和分支。agent 经 MCP 的 `history`(某个 worktree 最近的轮次)/ `recall`(跨所有项目搜轮次)读同一份数据。
- **旧版快照**:每个 worktree 5 格的环形缓冲,记录未提交改动,支持对比和回滚。hook 已不再记录;`gtree snapshot` 命令和已有数据保留,时间线里有只读入口。
- **AI 标注**(gtree-ai,未接入):对没有标签的轮次按 diff 懒生成一句话摘要,并发但限流(默认 5),按完成顺序写回。

## 界面插件

两种插件:**界面功能插件**(本节,`crates/gtree-ui/src/plugins/`)和 **agent 插件**(见「委派与 agent 插件」)。设置 →「插件」两种都列。

界面功能插件是能单独开关的内置功能:

- **Markdown 预览**:gpui-component 的 `TextView::markdown`,渲染编辑器里的当前内容(源码 / 预览状态在 `RootView.md_source`,默认预览)。宽代码块靠 `vendor/gpui-base` 的补丁(`text/node.rs`)横向滚动;宽表格用组件自带的 `TextViewStyle::table` overflow。
- **PDF 预览**(`plugins/pdf.rs`):后台线程用 CoreGraphics(`CGPDFDocument` → 位图上下文)画页。`PdfView` 是独立 Entity,只画看得见的页,最多留 8 张 `RenderImage`,其余 `drop_image`(不用 `img(path)`,它的全局缓存永不淘汰)。暂不支持 Windows / Linux。
- 开关存在 `~/.gtree/settings.json` 的 `plugin.<id>`(0 / 1,没有 = 开);`plugins::viewer_for(path)` 决定用哪个查看器。关掉的插件不出现在文件页和 ⌘⇧P 里。
- **以后可下载的插件**(带大型库的)会是独立的可执行程序,点「安装」才下载并校验签名,经 stdin / stdout 通信 —— 不做进程内动态加载(Rust 没有稳定 ABI)。

**命令面板(⌘⇧P)**和 ⌘P 共用一个浮层:输入以 `>` 开头就搜命令。命令就是菜单 / 快捷键背后的 action(`quick_open::commands`);执行时把焦点还给根视图再 `window.dispatch_action`,和按快捷键走同一条路。只列当前上下文能用的命令。插件的命令也加在这里。
