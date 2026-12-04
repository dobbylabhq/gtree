# Agent 网络

> English: [agent-network.md](agent-network.md)

设计说明:为什么要有 agent 网络、它是什么、遵守哪些规则。实现细节见
[architecture.zh-CN.md](architecture.zh-CN.md)(「Agent 协作网络」「委派与 agent 插件」)。

## 要解决的问题

用户同时开着几个项目,每个项目有几个 worktree,项目之间还互相依赖(网站调后端接口、App 用共享 crate)。每个 worktree
里都可能跑着一个 agent。

没有 gtree 时这些 agent 互相看不见:在 `backend` 改登录接口的 agent 不知道 `website` 那边有人在改调用方;新会话也不知道
这条分支上一个会话做到哪、试过什么。`git log` 只有结果,没有意图和过程。

目标:**装了 gtree,agent 就有了眼睛** —— 能看到别的项目、别的 worktree 里的 agent 在干什么,能问它们、把活委派给它们;
用户在一处看清这一切,并能**从任何一个 worktree 开始工作**。

## 决策

| # | 决策 | 理由 |
|---|---|---|
| 1 | 问别的 agent,回答的是它的**会话分身**,不是它本人 | 它可能正忙,或用户正在和它对话。分身带着全部上下文回答,答完即弃 |
| 2 | 看和问自动放行;**委派要用户批准** | 看 / 问只读。委派会花钱、会改代码 —— 半夜派出五个 agent 必须拦得住 |
| 3 | 视图是一张**图**(项目 → worktree → agent),图上任一 worktree 都能新开会话或问那里的 agent | gtree 是开始工作的地方,不只是旁观 |
| 4 | **不以向量索引为地基**:结构化关系 + 文本检索,存本地 SQLite | agent 要的是精确指路(谁在改哪个文件、为什么),不是「大概相似」;代码天天变,向量索引永远过时 |
| 5 | **gtree 自己不思考** | 拆任务、决定问谁是发起方 agent 的事。gtree 一旦自己拿主意,就和 agent 抢方向盘,也没人说得清是谁做的决定 |

## 概念

- **项目**:加进 gtree 的仓库(侧栏的「项目」)。
- **Worktree**:项目里的一条工作线。
- **Agent**:某个 worktree 里的一个 agent 会话。在 gtree 内嵌终端里起的完全受管(终端归 gtree);用户在别的终端里起的
  能看、能问(会话记录在磁盘上),不能委派。
- **依赖边**:从清单文件自动识别(Cargo 的 `path` / `git` 依赖;npm 的 `file:` / `link:` 依赖和包名;Go 的 `require` /
  `replace`),或由用户声明(「website 调用 backend 的 API」)。
- **链**:一次协作的调用树。你在跟谁说话,谁就是根;它看 / 问 / 委派别人时,下面长出子节点。可以同时有多条链。

## 三种动作

| 动作 | 机制 | 打扰对方 | 成本 |
|---|---|---|---|
| **看** | 查账本和 git:对方在哪个项目 / 分支、在干什么、动了哪些文件 | 否 | ≈0,不调模型 |
| **问** | `claude -p --resume <对方会话> --fork-session "<问题>" --output-format json`,取回答,丢弃分身 | 否 | 一次模型调用 |
| **委派** | 用户批准后,在目标 worktree 新开一个可见的 agent 标签专做这件事 | 否 | 一个完整任务 |

「问」的实测行为:分身凭原会话的上下文答对;原会话记录不变(行数、哈希都相同);JSON 回答带 `result` / `session_id` /
`total_cost_usd` / `usage`,并命中提示缓存。每问一次会留下一份分身记录,所以 gtree 在账本里记下分身 id,不让它们出现在
普通的历史对话列表里。

「问」只对 Claude Code 会话有效(依赖 `claude --fork-session`)。注意:`claude -p` 的用量与 Claude 订阅的交互额度分开计费。

## 视图(待处理)

第一屏回答「有没有在等我的;没有的话,我的 agent 都在干什么」:在等你 / 值得一看 / 正在干活。每行可点,打开那个会话;
agent 之间的往来(谁在问谁、谁给谁留了话、谁委派了什么)挂在相关那一行下面,你问的问题的回答原地展开。

下面是**项目关系图**:项目(按依赖边连起来)→ worktree → agent,进行中的对话实时连线。像地图一样拖动缩放(双指 /
⌘+滚轮以指针为中心缩放,双击空白处适应窗口)。点任一 worktree 开始工作:

- **新开会话**:在那里开一个 agent 标签,首句就是你写的话;它成为一条新链的根。
- **问这里的 AI**:问现有会话的分身;agent 本人不被打断。

「去看看」跳到会话:gtree 终端里的切到那个标签;别的终端里的打开只读回放(激活别的 App 的窗口需要「自动化」权限,
gtree 不申请)。

## gtree 的角色

**不是 agent,是这些 agent 的操作系统、交换机和黑匣子。**

| 角色 | 做什么 | 为什么只能是 gtree |
|---|---|---|
| 户籍 | 知道有哪些项目、worktree、agent 进程,以及进程对应哪个会话 | 进程是 gtree 起的(持有 PTY),会话 id 由 hook 上报 |
| 交换机 | agent 之间不直接通信,一律走 gtree 的 MCP 工具 | agent 自己跑 `claude -p` 也行,但不知道对方的会话 id,也没人看得见、管得住 |
| 守门人 | 批准、层数上限、并发上限、禁止递归提问、不打断忙着的 agent | 规则只能在中心点执行 |
| 记录员 | 每次看 / 问 / 委派都写进账本 | 关系图和回溯的数据来源 |
| 窗口 | 把过程画出来,人随时能介入 | 用户应该看得到底层怎么运作 |

gtree **不**拆任务、不决定问谁、不存代码(那是 git 的事)、不用自己的模型做总结。

## 数据:本地 SQLite 账本

`~/.gtree/gtree.db`,WAL 模式(hook 子进程 `gtree agent-event` 和界面并发写;单条插入毫秒级,hook 不会拖住对话)。
rusqlite bundled,只在本地。

| 表 | 内容 | 来源 |
|---|---|---|
| projects | 登记的项目(根目录、名字) | 打开的仓库;MCP 和 hook 遇到没登记的顺手登记 |
| deps | 依赖边(自动 / 手动) | 清单扫描 + 用户声明 |
| events | 只追加:会话开始 / 结束、提问、状态变化 | hook |
| edits | 哪个会话改了哪个文件,供撞车提醒用 | hook |
| links | 链上的边:谁看 / 问 / 委派了谁、问题、回答、耗时、费用、状态、分身会话 id | MCP 调用 |
| turns | 每轮一行:提问、摘要、文件、检查点、所属任务 | Stop hook |
| tasks / task_events | 任务及其时间线(见 [handoff.zh-CN.md](handoff.zh-CN.md)) | hook + 交接 |

账本大部分是可重建数据(会话记录、git)的索引。只存在于 gtree 里的是:交接摘要、任务时间线、链上的问答、手动依赖边。

hook 事件除了写各 worktree 的 agent 状态文件(界面读它),还追加进账本。项目在打开时登记;MCP 和 hook 遇到未知项目当场
登记。每次「看」类 MCP 调用也记一笔,所以「谁在看谁」同样可见。

## 接口

**MCP(agent 主动问,主通道)** —— `gtree mcp`(stdio),连上 agent 时注册:

| 工具 | 动作 | 放行 |
|---|---|---|
| `who_is_working(project?)` | 看:哪些 agent 在干活、在干什么 | 自动 |
| `who_touches(path)` | 看:谁在改这个文件(包括依赖它的项目) | 自动 |
| `project_deps(project?)` | 看:这个项目依赖谁、被谁依赖 | 自动 |
| `history(worktree?)` | 看:某个 worktree 之前的轮次和交接摘要 | 自动 |
| `recall(query)` | 跨项目搜以前的轮次 | 自动 |
| `ask(worktree, question)` | 问:由会话分身回答 | 自动 |
| `tell` / `read_message` / `wait_reply` | 给别的会话留话、读回复 | 自动 |
| `handoff` / `task` | 把手上的任务交给另一个 agent;读任务时间线(见 [handoff.zh-CN.md](handoff.zh-CN.md)) | **交接要批准** |
| `open_agent_tab`、`send_to_tab`、`wait_tab_idle`、`read_tab_result` … | 委派的基础能力(内置的 `delegate` 插件把它们组合起来) | **开标签和发话要批准** |

另有一组模拟器工具(`sim_*`,装了 Xcode 才列出),见 architecture.zh-CN.md「内置 iOS 模拟器」。

**hook(被动,辅助通道)**:`SessionStart` 只注入和这个会话相关的几条(按依赖边和文件重叠筛选)—— 多了反而干扰 agent。

## 记忆

- **每一轮**:Stop 时 `gtree agent-event` 起一个脱离的 `gtree checkpoint`(不拖住 Claude),把这一轮记进 `turns`:完整提问、
  **交接摘要**(会话记录里 agent 最后一段文字回复,不另调模型)、动过的文件、检查点。
- **检查点**:只在 worktree 相对上一个检查点(或 HEAD)有变化时打。用临时 `GIT_INDEX_FILE`:`read-tree HEAD` → `add -u`
  → 加入 1 MB 以内的未跟踪文件 → `write-tree` → `commit-tree`,存到 `refs/gtree/agent/<会话>`。**不碰用户的暂存区、分支和
  log**(有测试锁住)。同一会话的检查点首尾相连;用户中间提交过,就从新 HEAD 重新开始。结束超过 30 天的会话连同 ref 一起清掉。
- **给新会话**:SessionStart 注入「这个 worktree 上一个会话:被问了什么、最后说了什么、动过哪些文件、检查点在哪
  (`git diff HEAD refs/gtree/agent/<会话>`)」。
- **给 agent**:`history` 按会话列出轮次;`recall` 跨项目搜以前的轮次(多词 AND,用 LIKE 而不是 FTS5 —— 数据量小,
  FTS5 默认分词也不切中文)。
- **给人看**:历史图的「Agent」开关(默认开)把最近 3 天的检查点 ref 画成从 HEAD 长出的泳道,标签是会话 id,标题是那一轮的提问。

## 委派

agent 可以把一整件事交给另一个 worktree。gtree 弹出**委派请求**卡片(谁、在哪、开什么、原文指令);你批准后,那里才开一个
可见的 Claude Code / Codex / Antigravity 标签。做完后结果回报给发起的 agent。同一张卡在手机上也能批准或拒绝,一边处理了另一边
随即消失。「这个项目总是允许」只能在电脑上设。

委派是基于 gtree 基础能力(开标签、发话、等空闲、读结论、请用户批准)的插件。在 `~/.gtree/plugins` 放一个 `plugin.toml` +
脚本,就能再加一套 agent 可调用的流程。

### 守门规则

- 看和问自动放行;开标签和发话要批准(或按项目「总是允许」,可在设置里撤销)。插件绕不过去。
- 委派最多 2 层;同时最多 4 个被委派的 agent 在干活。
- 分身只答不改:禁用改文件和跑命令的工具(`Edit Write MultiEdit NotebookEdit Bash`)。
- 不许递归:分身带 `GTREE_FORK=1` 运行,它的 MCP 服务拒绝再问别人;hook 忽略它的事件。
- 分身在对方会话的工作目录里运行(Claude 按 cwd 找会话记录),并清掉继承来的 Claude 会话标记变量。

## 跨人协作

同一套交互延伸到队友(侧栏**队友**),但传输方式不同:gtree 只通过团队自己的 git 仓库同步元数据和消息,代码仍在各自的 git
远端。

**安全规则**:队友发来的任何东西,对你的 agent 来说都是外部输入,可能带提示注入。来自别人的留话或委派**一律**要接收方本人批准,
由 gtree 强制执行,批准前展示完整原文和来源。「问」的回答会回到别人那里,所以可以按项目关掉。

## 未决问题

- 分叉一个仍在被交互进程写入的会话是否总是安全?
- 依赖识别接下来覆盖哪些生态(目前 Cargo / npm / Go)。
