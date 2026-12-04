# 交接(handoff):任务不绑在某一个 agent 上

> 2026-11-27 用户定方向:任何时候 agent 都能唤起别的 agent 来做,接手方知道之前的过程;断网、程序重启、用量限制之后任何时候都能接着做 ——
> **任务能在任何时候换模型**。全程内存、CPU 要做到极致。本文是设计,实现按文末分阶段做(todo B20)。

## 一、目标与不做什么

**目标**(用户视角,界面上只出现这些说法):

1. **换个 agent 接着做**:在终端里对 agent 说「交给 Codex」、敲 `gtree handoff codex`、或点界面上的按钮,三处同一个结果 ——
   同一条线开一个 Codex 标签,它已经知道这件事做到哪了,接着干。
2. **找帮手**:agent 干到一半自己叫另一个 agent 帮一段(审一遍、写测试、换个模型试),帮完把结论交回来。
3. **断了能接上**:额度用完、断网、要重新登录、gtree 重启 —— 标签上直接写原因和「几点恢复」;能恢复时原来的 agent 接着做,
   等不了就一键交给别的 agent。
4. **看得见过程**:每件事有一条时间线:谁做了哪几轮、结论是什么、什么时候断的、交给了谁。

**不做 / 坚持**:

- 换 agent 会花钱、会改代码:**默认要用户点头**(同委派),可以「这个项目总是允许」。不做静默自动切换。
- 不改 agent 原生的使用方式:接手方就是一个真终端里的原版 CLI(Claude Code / Codex …),用户照常用。不像 T3 Code 那样把 agent 收进自己画的聊天界面(那条路要走 Agent SDK:Anthropic 不允许第三方产品未经批准用 Claude 订阅登录跑 SDK,且 2026-06-15 起 SDK 和 `claude -p` 的用量单独计、不算订阅额度)。
  **注意 gtree 自己的「问」用的就是 `claude -p --fork-session`,也落在那份单独额度里** —— 交接时别依赖「问」原 agent。
- 不把整段对话塞给接手方:交接包只放摘要(有上限),细节由接手方按需通过 MCP 拉。

## 二、概念:任务

**任务**是账本里的一条记录,不属于任何一个 agent 会话。一个任务挂着:

| 字段 | 来源 | 现在有没有 |
|---|---|---|
| 目标 + 用户后来追加的每句要求 | 会话里的真人提问(`claude_sessions` 的判定) | 有(`turns.prompt`) |
| 每一轮谁做的、结论 | hook Stop + 会话记录最后一段回复 | 有(`turns.summary`、`turns.session`) |
| 改了哪些文件、检查点 | `memory::checkpoint`(`refs/gtree/agent/<会话>`) | 有 |
| 计划 / TODO 勾到哪了 | Claude 的 `TodoWrite`、Codex 的 `update_plan`(会话记录里) | **没有,要加** |
| 现在谁在做、什么状态 | hook 状态(`agent_watch`) | 有,但按会话不按任务 |
| 中断原因、几点恢复 | 会话记录里的 API 错误(见第四节) | **没有,要加** |
| 交接 / 帮手的往来 | 委派的 `links` | 部分有 |

所以任务主要是**把已有的东西按「一件事」串起来**,真正新增的只有:任务本身、TODO 提取、中断识别、交接动作。

**会话怎么归到任务**:

- 新会话开在某条线上、没有指定任务 → 新建一个任务(目标 = 它的第一句真人提问)。
- 交接 / 帮手开出来的会话 → 启动时带环境变量 `GTREE_TASK=<任务 id>`(同 `GTREE_TAB` 的做法),hook 的 SessionStart 读到就挂到那个任务上。
- 「重启后接回」的会话 → 沿用原任务(`claude --resume` 是同一个会话 id)。
- 用户在同一个会话里换了话题:不拆(判断不可靠)。用户可以在时间线上「从这里开始算新任务」—— P3 再做,先不做。

## 三、三个入口,一个动作

所有入口最后都调同一个 `handoff(任务, 接手方, 方式, 附言)`:

| 入口 | 怎么用 | 走到哪 |
|---|---|---|
| agent 的终端里 | 对 agent 说「交给 Codex」「让 Codex 帮你写测试」 | agent 调 MCP 工具 `handoff` |
| agent 的终端里(可选) | `/handoff codex`(随 Claude Code 集成装的命令) | 同上 |
| 任何 shell | `gtree handoff codex [--help-only] [--note "…"]` | gtree 开着:`gtree call` 进界面;没开:**就地 `exec codex "<交接包>"`**,脱离界面也能用 |
| 界面 | 标签右键 / 开始页 / 中断提示里的「换 … 接着做」 | 直接调 |

**两种方式**:

- **接手**(takeover):原 agent 已停或让出,接手方在**同一个 worktree** 继续 —— 不会撞车。原 agent 还在干活时先问用户「先停掉 Claude 吗?」(`interrupt_tab`)。
- **帮手**(assist):原 agent 继续,帮手在**另一个 worktree**(复用已有的委派 `open_agent_tab` / `wait_tab_idle`),做完结论回到原任务时间线,并通过 `tell` 告诉原 agent。

## 四、中断识别(已有真实样本)

在用户本机 2026-10 至 11 月的 Claude Code 会话记录里实测:**811 条 API 错误、557 个会话**,每条都是结构化的
`"isApiErrorMessage": true` + `"error": "<类型>"`,正文带人话(额度的还带恢复时间):

| `error` | 例(原文) | 归为 |
|---|---|---|
| `rate_limit` | `You've hit your weekly limit · resets Nov 22 at 5am (Asia/Shanghai)` / `5-hour limit · resets 2:40pm` / `You're out of usage credits` | 额度用完(解析恢复时间) |
| `rate_limit`(第三方网关) | `API Error: Request rejected (429) · …` | 限流(无恢复时间) |
| `server_error` | `Connection lost mid-response` / `Your computer went to sleep mid-response` / `Can't reach the API server … (ENOTFOUND)` | 断网 |
| `authentication_failed` / `oauth_org_not_allowed` | `OAuth access token has expired` / `403 Subscription quota is insufficient` | 要重新登录 |
| `invalid_request` | `Prompt is too long` | 上下文太长(建议 `/compact` 或交接) |

识别放在 **gtree-core**(纯函数,有样本做测试),各家 agent 的格式差异进 `HookAdapter`:新加 `fn interruption(&self, record: &Value) -> Option<Interruption>`。
Codex、Antigravity 的错误记录格式要各抓一份样本再写(Antigravity 已有 `terminationReason: ERROR`)。

**什么时候读**:不轮询。hook 的 Stop / Notification(以及 Claude Code 若有的「出错结束」事件,**待实测**)本来就会起一次 `gtree agent-event`,
在这一次里顺手读会话记录**从上次读到的位置往后的末尾**(有上限,≤64KB),认出中断就写进状态。gtree 界面那边照旧从 `agent_watch` 的快照拿。

**「快到上限」的提前告警**:本机记录里没找到这类文字(可能只显示在 Claude Code 界面上、不落盘)。P1 先只做「已经用完」;提前告警等抓到样本再说,别凭印象写。

### 各家能拿到的信号(2026-11-30 用用户本机数据核对)

| | 进度 | 被迫停下 | 提前告警 | 主动交接 |
|---|---|---|---|---|
| Claude Code | TodoWrite | `StopFailure`(P1 已接) | 无(记录里只有「已用完」) | MCP |
| Codex | `update_plan`(本机记录里没出现过) | 样本待抓 | **token_count 的 `rate_limits`**:`used_percent` / `window_minutes` / `resets_at` / `rate_limit_reached_type` | MCP |
| Antigravity | transcript 的 `PLANNER_RESPONSE` | Stop 的 `terminationReason: ERROR`;本机 10 段对话提到额度 / 限流可抽样 | 未知(有 credits 概念) | MCP |
| 其他(B18) | 各家文档有 | 各家文档有 | 未知 | 接 MCP 后 |

### 没有现成信号时的兜底(保证任何 agent 都能唤起交接)

1. **进度**:用 gtree 自己的每一轮记录(提问 / 结论 / 文件 / 检查点),不依赖各家格式;连 hook 都没有的,用终端标题判忙闲 + `git diff`。交接包按「有什么用什么」拼。
2. **停下**:没有结构化错误时,在「它刚停下 / 进程退出」那一刻读一次终端末尾几行认常见报错字样(rate limit / quota / 429 / unauthorized / 连不上);
   认不出就写「看起来停住了」,不猜原因。只读这一次,不轮询。
3. **主动交接**:接了 gtree MCP 的调 `handoff`;没接的只要能跑命令就用 `gtree handoff <agent>`;用户随时可点 / 可说。
   原 agent 还有额度时让它自己写交接说明附上(最准);已经用完的只能靠记录拼。
4. **提前告警**:先做 Codex(`rate_limits.used_percent` 过线提醒);Claude 等找到可靠信号再补(可查状态栏数据是否带额度,待实测)。

### 「换谁接着做」决策卡(P2 交互规格,用户 2026-11-30 认可)

出现在终端下方(P1 提示条展开)、「待处理」、电脑通知、手机推送。内容:
- 手上的事:目标、TODO 还剩几项、最后在做什么、没提交的改动数 —— 让用户判断活还剩多大;
- 候选:每个已装好且登录的 agent,写可用状态(额度已用百分比若有、几点恢复);原 agent 选项是「等它 HH:MM 恢复,到点提醒我」;最后一项「我自己来」;
- 推荐项:可用且额度够的;用户在这个项目选过一次后默认推荐上次的选择;⌘↩ 选推荐、数字键选、Esc 关;可勾「这个项目以后直接交给 X(仍会通知你)」。
- agent 主动交接 / 用户在终端里说「交给 X」也弹这张卡,推荐项就是被点名的那个,**用户可以在卡上改成别的**(现在的委派卡片只能批或拒,改不了交给谁)。

## 五、交接包

接手方的第一句话。**有上限(≤ 6KB)**,由 gtree-core 的纯函数从账本数据拼出来(不调模型、不花钱、几毫秒):

```
你在接手一件进行中的事(gtree 任务 #<id>,上一位:Claude Code,因为「额度用完 · 5 点恢复」交给你)。
目标:<第一句真人提问,截断>
后来的要求:<后续真人提问,各一行,最多 N 条>
进展:<最近几轮的结论,各一段,截断;更早的只写条数>
TODO:<勾到哪了>
现场:没提交的改动 <git diff --stat>;最近检查点 <hash>
最后在做:<最后一轮的结论 / 中断前最后一段回复>
要更多细节:调 gtree 的 MCP 工具 task(id=<id>) 看完整时间线;history / recall 照常能用。
<用户或上一位 agent 的附言>
```

中英两份(`gtree_net::tr`),按界面语言选。帮手方式另加「做完把结论写清楚,会自动交回给 <原 agent>」。

## 六、能接着做

| 中断 | 原 agent 能接着做时 | 等不了时 |
|---|---|---|
| gtree 重启 | 已有:重启后原位接回(`session_restore`),在干活的发「接着做」 | — |
| 断网 | 网络恢复后对原标签说一句「继续」(`say_to_tab`,按现有的草稿检查) | 换别的 agent(它也要网,一般意义不大) |
| 额度用完 | 到「几点恢复」时提醒;用户同意过的话自动说「继续」 | 一键交给别的 agent;恢复后可交回 |
| 要重新登录 | 标签上提示「在这个终端里 /login」 | 换别的 agent |
| 上下文太长 | 提示 `/compact` | 交接(交接包本身就是压缩过的上下文) |
| agent 进程没了 / 卡死 | 已有:续接历史会话 | 从时间线 + 检查点交给任何 agent |

## 七、分层落点

```
gtree-core   interrupt.rs   会话记录里的错误记录 → Interruption{kind, resets_at, at}(纯函数 + 真实样本测试)
             task.rs        Task / TaskEvent 类型;brief() 拼交接包(纯函数,带上限)
             todo 提取      TodoWrite / update_plan → 勾选状态(随会话记录增量读,不另扫)
             hook_adapter   每家 agent 的 interruption() / todo 格式
gtree-net    ledger v5      tasks、task_events 两张表;turns 加 task 列;按 tasks_rev 触发器给出签名(同 links_rev,O(1))
             handoff.rs     handoff() 的编排:建会话 → 审批 → 开标签(GTREE_TASK)→ 记事件 → 帮手完成时回报
             mcp            新工具 handoff、task;open_agent_tab 挂上任务
             agent-event    Stop / Notification 时读末尾认中断、挂任务、记 task_events
gtree-ui     state/task     任务快照:跟着 agent_watch 那一拍一起出(不另起轮询),只放「开着的任务」的摘要
             views          标签上的中断标记、换手卡片(复用委派卡片)、任务时间线(uniform_list,按需分页读)
             main.rs        子命令 `gtree handoff`、`gtree task`
             AgentProvider  spawn_command 已支持首句 prompt;加 env GTREE_TASK
```

## 八、性能(硬约束,验收时量)

用户要求「内存和 CPU 极致的好」。这一套绝大部分是**已有事件上的附加记录**,原则:

1. **空闲零开销**:不新加轮询。中断识别挂在 hook 本来就有的那一次进程上;界面的任务快照跟着 `agent_watch` 已有的 2 秒一拍出,签名没变不读库。
   唯一的定时器:**只在**有「等恢复」的任务时存在,定在最早的恢复时间点(一个 timer,不是每秒检查);断网的重试按 30s→60s→120s 退避,没有断网任务就没有它。
2. **只增量读**:会话记录从上次的偏移往后读,末尾有上限;TODO 提取并进现有的会话索引增量解析,不另扫一遍。
3. **主线程不碰 IO**:账本读写、git diff --stat、拼交接包都在后台;界面只读内存快照。
4. **内存有上限**:常驻的只有「开着的任务」的一行摘要(几百字节 × 任务数);时间线打开时才按页读(每页 50 条),关了就放;交接包现拼现用。
5. **磁盘有上限**:task_events 并进 `Ledger::prune_old`(已结束的任务 90 天)。
6. **验收要数字**:release 版空闲 30 秒 CPU 时间、物理内存在有 / 没有这套功能时持平(差异 < 1%);hook 那一次 `agent-event` 的耗时增加 < 5ms;
   时间线 1 万条事件时打开 < 50ms。量法同 todo C4 / B14(按进程 CPU 时间差、`vmmap --summary`、全机只起一个调试实例)。

## 九、分阶段

| 阶段 | 内容 | 验收 |
|---|---|---|
| **P1 认出中断** | core `interrupt.rs` + 样本测试;agent-event 读末尾;标签 / 侧栏 / 待处理显示「额度用完 · 5 点恢复」「断网」「要重新登录」;手机「等你」同步 | 用本机真实样本回放全对;release 空闲开销不变 |
| **P2 任务 + 接手** | ledger v5;会话挂任务;交接包;`handoff` 的接手方式(界面按钮、`gtree handoff`、MCP);Claude ↔ Codex | 断在额度用完的 Claude 任务,一步交给 Codex,Codex 第一句就知道做到哪;没开 gtree 时 `gtree handoff codex` 就地起 |
| **P3 帮手挂任务 + 重启后接着做**(2026-12-02 缩小) | 委派开标签时带上发起方的 `GTREE_TASK`,帮手的每一轮挂在同一任务下、结论进任务事件;重启前「在干活 / 被迫停下」的会话接回后提示「要接着做吗」,点了才发「继续」 | Claude 委派 Codex 写测试,`task` 工具 / 交接包里看得到 Codex 那几轮;干活中重启 gtree,接回的标签出提示,点一下接着跑 |
| ~~P4 自动接着做~~(2026-12-02 撤) | Claude Code 自己会做:额度恢复时它往输入队列塞「Continue the task…」(本机记录 `queue-operation`),短暂断网自己退避重试。gtree 不重复做;它管不到的「等额度期间进程没了」并进 P3 的重启提示 | — |
| **P5 更多接手方** | Gemini CLI / Copilot / OpenCode(B18,走 ACP 或 hook) | 同 P2 验收换成这些 |

**任务时间线界面暂不做**(2026-12-02 用户定):演示过「在 AI 每一轮里按任务列、插交接 / 中断标记行」,用户评价平庸,现有「AI 每一轮」的流水账展示也要重想;等真用几周、知道最想看什么再设计。帮手方式不单独做:Claude 自己的 subagent + gtree 已有的委派(能选 codex / antigravity)已经覆盖,只缺挂任务。

界面部分动手前照例先过产品视角子 agent:用户不用理解「任务对象 / 交接包」,只看到「换个 agent 接着做」「断了 · 几点恢复」。

## 十、待实测 / 未定

- Claude Code 撞额度时 hook 会不会有专门的「出错结束」事件(否则只能等下一次 Stop / Notification,或在 `agent_watch` 发现标题停了时读一次末尾)。
- Codex 的额度 / 断网错误在它的会话记录里长什么样(要抓样本)。
- 「快到上限」的提前告警有没有落盘的信号。
- 交接包里要不要放没提交改动的具体 diff(现在只放 stat;具体 diff 让接手方自己 `git diff`,省上下文)。

## 十一、P2 实现记录(2026-11-30,和上文设计的出入)

- **交接包开头**用产品评审定稿的文案(「【gtree 转交】这件事原来由 Claude Code 在做,它额度用完了(17:00 恢复),用户让你接着做。下面是它做到的地方:」),
  原因按中断种类换;「任务 #id」挪到最后「要更多细节」那行。「最后在做」和最后一轮的结论一样时不重复写。
- **会话挂任务**放在 `gtree agent-event` 里,只看 SessionStart / UserPromptSubmit / StopFailure;「属于哪个任务」不建映射表,看 task_events 里会话最近一条。
  新任务在第一句**真人提问**时建(斜杠命令、gtree 的「[自动]」通知不算),不是 SessionStart。
- **任务的结束**:P2 没有可靠的「做完」信号,`done` 只留接口;90 天没动静的任务连时间线一起清。
- **TODO**:本机 2400 段 Claude Code 记录里一次 TodoWrite 都没有(新版用别的方式),Codex 记录里也没有 update_plan —— 两种格式都按文档实现、
  有单测,读不到就省略。
- **候选状态**:Claude 的登录看 `~/.claude.json` 里的 `oauthAccount`(只找子串)/ `.credentials.json` / `ANTHROPIC_API_KEY`,不碰钥匙串;
  Codex 跑 `codex login status`(3 秒超时)。都缓存 60 秒,只在卡片打开时后台读。
- **决策卡**取代了临时借用委派审批卡的方案(架构师决定):去掉「我自己来」和「到点提醒我」;原 agent 那一行按原因写成「等它 17:00 恢复」等,点它 = Esc。
  「这个项目以后不再问」记在偏好 `handoff.auto`(项目根 → agent),和委派的「总是允许」分开。
- **命令行**:界面开着时也走决策卡(用户在卡上点头),界面没开时就地 exec 不再另外确认(命令是用户自己敲的);原 agent 还在干活时要 `--force`。
- **交回**:只认「额度到了恢复时间」这一种恢复(断网 / 登录的恢复检测在 P4);接手方要空闲。

## 十二、P3 实现记录(2026-12-02,和上文设计的出入)

**委派挂任务**
- MCP `open_agent_tab`:发起方会话属于某个任务(`task_of_session`,P2 的查询)时,`Cmd::OpenTab` 多带 `task`(0 不序列化 ——
  和老版本请求一字不差;老界面收到带 `task` 的也只是忽略)。用户批准、标签开出来之后记一条 **`delegate`** 事件
  (agent = 帮手,session = 发起方,detail =「帮手的 worktree: 要它做的事」,截 300 字节)。`gtree call open_agent_tab`(插件)同一条路。
- 帮手标签的环境:`GTREE_TASK=<id>` **加 `GTREE_TASK_ROLE=assist`**。设计里只说带 `GTREE_TASK`,但那样帮手的 SessionStart 会走接手方的
  `attach_session`、成为「现在谁在做」,之后发起方和帮手每说一句就把 owner 抢来抢去,原 agent 还在干活的判断、交接包的「上一位」都会错。
  所以加了身份:帮手挂上来记 **`assist`** 事件(detail = 帮手所在 worktree),**不**改 owner;它说话(UserPromptSubmit)、被迫停下(StopFailure)
  都不改任务的 owner 和状态(停的是帮手,原 agent 还在做)。「是不是帮手」按时间线查(`is_helper`,走会话索引),不靠环境变量 ——
  帮手被重启接回(`--resume` 不带 GTREE_TASK)后照样认得出。
- 帮手的每一轮:`record_turn` 本来就按会话把这一轮归到任务上(turns.task + 时间线 turn),只把取 agent 名的那句查询加上 `assist`。
- `EventKind` 加 `Delegate` / `Assist`,账本存字符串;认不出的(更新的版本写的)仍按 `start` 读。老版本读到这两种也按 start,只是时间线多两条「开始」。
- `task` 工具:委派一条「委派给 Codex: <worktree>: <事>」,帮手加入一条,帮手那一轮写成「一轮 Codex(帮手 @ <worktree 全路径>)」。
  交接包:帮手那一轮的提问前加「[帮手 Codex @ <worktree 目录名>]」;帮手的提问(委派原文)**不**算「后来的要求」(task_sessions 只取 start / resume)。
- 发起方不属于任何任务(没装 hook、会话 id 认不出)时什么都不带、不记,行为同 P2 之前。

**重启后接着做**
- 恢复记录(`~/.gtree/sessions.json`)加 `interrupted`(hook 状态里有 P1 认出的中断);老记录没有它按没停下读,`busy` 照旧认 ——
  从老版本自更新重启上来时,在干活的照样会问。新记录 `interrupted=false` 不写,老版本读新记录不受影响。
- **在干活 / 等授权的照旧自动接着做**(用户定过的行为,d6fbb9c;审查时纠正:第一版把它也改成了「先问」,已撤回)。
  **被迫停下的**才不自动发 —— 额度没恢复、网没好时发了也白发 —— 改成终端下方一条提示「重启前做到一半,要接着做吗? 接着做 · 不用了」,
  点「接着做」才走同一条 `continue_when_ready` → `say_to_tab(SayPolicy::Restore)`,发另一句(「你上次做到一半被迫停下了…」)。
  两样都受原来那个设置项管(开关名、⌘Q 确认框不改,设置说明补了一句「出错停下的会先问你」),关掉就只接回。
- 提示(只有被迫停下的)挂在标签上(`TabGuard::resume_offer`),渲染只读这个标志;用户自己在这个标签发过话(`submit_times` 非空,随 agent_watch 那一拍查)
  或点「不用了」就清;还没理的,每 2 秒的恢复记录照旧记成 busy / interrupted,再重启一次不丢。
- 分类(`offer_of`,有单测):有会话 id 且被迫停下 → 问;有会话 id 且在干活 / 等授权 → 自动接着做;其余什么都不做。agy / Codex 的标题看不出状态,拿不到 hook 状态时记成空闲,
  不问(不猜)。「起好了没」对这两家不看标题,交给 `say_to_tab` 判(要求开了括号粘贴、不在忙),没起来下一拍再试;「接回之后的 hook 状态」
  从标签起的时间算,不从点按钮的时间算(用户可能过一阵才点)。
- 调试版 `GTREE_DEBUG_PANES` 加 `offers` / `offer-go` / `offer-no`。

**验收**(临时 HOME + `env -i` + PATH 里的假 claude,能 `--resume` 同一会话、`FAKE_ANSWER_SECS=600` 让它一直在干活):
干活中 kill gtree → `sessions.json` 记 `busy: true` → 重启后日志 `sessions restored … continued=1 offered=0`,不用点,假 claude 起好就收到
「gtree 刚才重启了…」;手写一份 `interrupted: true` 的记录重启 → `offered=1`,10 秒内假 claude 没收到任何输入,`offer-go` 之后才收到
「你上次做到一半被迫停下了…」。委派:真二进制喂帮手的 hook 事件(带 GTREE_TASK + assist),时间线 `assist|codex`、
owner 仍是 claude,`gtree call task` 列出「帮手加入 Codex」。没做:「问用户点批准卡片」那一步的端到端(要人点),由单测和 rpc 编解码测试覆盖;
锁屏,提示条没截到图。
