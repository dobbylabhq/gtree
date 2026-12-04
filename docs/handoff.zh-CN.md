# 交接

> English: [handoff.md](handoff.md)

任务不绑在某一个 agent 上。任何时候都能换另一个 agent 接手(或来帮忙),它知道之前发生了什么。额度用完、断网、要重新登录、
gtree 重启之后,活总能接着做 —— **任务随时能换模型**。

## 目标与不做什么

用户看到的(界面上只用这些说法):

1. **换个 agent 接着做**:对 agent 说「交给 Codex」、运行 `gtree handoff codex`,或点 gtree 里的按钮 —— 三处效果相同:
   同一个 worktree 开一个 Codex 标签,它已经知道事情做到哪了。
2. **找帮手**:agent 做到一半请另一个 agent 帮一段(审一遍、写测试、换个模型试),帮手的结论交回来。
3. **断了能接上**:额度用完、断网、登录过期、gtree 重启 —— 标签上写明为什么停、几点恢复。原 agent 能继续就继续;等不了就交给别的 agent。
4. **过程看得见**:每个任务有一条时间线 —— 谁做了哪几轮、结论是什么、什么时候断的、谁接的手。

原则:

- 换 agent 会花钱、会改代码:**默认要用户点头**(同委派),可按项目设为总是允许。不做静默自动切换。
- agent 照原样用:接手方就是真终端里的原版 CLI(Claude Code、Codex …)。gtree 不把 agent 包进自己的聊天界面。
- gtree 自己的「问」用 `claude -p --fork-session`,与订阅用量分开计费 —— 交接不依赖去问原 agent。
- 不把整段对话交给接手方:交接说明是有上限的摘要,细节通过 MCP 按需取。

## 任务

**任务**是账本里的一条记录,不属于任何一个 agent 会话。它把这些串起来:

| 字段 | 来源 |
|---|---|
| 目标 + 用户后来的每句要求 | 会话里的真人提问(`turns.prompt`) |
| 每一轮谁做的、结论 | Stop hook + 会话最后一段回复(`turns.summary`、`turns.session`) |
| 改过的文件、检查点 | `memory::checkpoint`(`refs/gtree/agent/<会话>`) |
| 计划 / TODO 进度 | Claude 的 `TodoWrite`、Codex 的 `update_plan`(取自会话记录;没有就省略) |
| 当前负责人和状态 | hook 状态(`agent_watch`) |
| 为什么停、几点恢复 | API 错误记录(见下文) |
| 交接与帮手 | `task_events` |

大部分是**把已有数据按「一件事」串起来**;新增的只有任务本身、TODO 提取、中断识别和交接动作。

**会话怎么归到任务**:

- 新会话开在某个 worktree 上、没指定任务 → 在它第一句**真人**提问时新建任务(斜杠命令和 gtree 的「[自动]」通知不算),
  目标就是这句话。
- 交接或委派开出的会话启动时带 `GTREE_TASK=<任务 id>`(同 `GTREE_TAB`);`gtree agent-event` 在 SessionStart /
  UserPromptSubmit / StopFailure 时把它挂上。会话属于哪个任务看它在 `task_events` 里最近的一条,没有单独的映射表。
- 重启后接回的会话沿用原任务(`claude --resume` 保持同一个会话 id)。
- 同一会话里换话题不拆(判断不可靠)。
- 目前没有可靠的「做完了」信号;90 天没有动静的任务连同时间线一起清掉。

## 一个动作,多个入口

所有入口都调同一个 `handoff(任务, 接手方, 方式, 附言)`:

| 入口 | 用法 | 走向 |
|---|---|---|
| agent 里 | 说「交给 Codex」/「让 Codex 写测试」 | MCP 工具 `handoff` |
| 任意 shell | `gtree handoff <agent> [--note "…"] [--task <id>] [--force]` | gtree 开着:在界面里弹决策卡;没开:**就地 `exec` 这个 agent**,交接说明作为首句(命令是你自己敲的,不再确认)。原 agent 还在干活时命令停下并说明(`--force` 照样交) |
| 界面 | 标签右键菜单 / 开始页 / 中断提示 | 直接调 |

**两种方式**:

- **接手**:原 agent 已停(或让出),接手方在**同一个 worktree** 继续 —— 不会撞车。原 agent 还在干活时,先请用户停掉它
  (`interrupt_tab`)。
- **帮手**:原 agent 继续干活,帮手通过委派在**另一个 worktree** 运行(`open_agent_tab` / `wait_tab_idle`)。帮手的轮次记在同一个任务下。

## 识别中断

Claude Code 把 API 错误以结构化记录写进会话记录:`"isApiErrorMessage": true`、`"error": "<类型>"`,外加一段人话(额度错误
带恢复时间)。遇到这类错误时,Claude Code 发 `StopFailure` hook 而不是 `Stop`。

| `error` | 原文示例 | 归为 |
|---|---|---|
| `rate_limit` | `You've hit your weekly limit · resets Nov 22 at 5am (Asia/Shanghai)` / `5-hour limit · resets 2:40pm` / `You're out of usage credits` | 额度用完(解析恢复时间) |
| `rate_limit`(第三方网关) | `API Error: Request rejected (429) · …` | 限流(没有恢复时间) |
| `server_error` | `Connection lost mid-response` / `Your computer went to sleep mid-response` / `Can't reach the API server … (ENOTFOUND)` | 断网 |
| `authentication_failed` / `oauth_org_not_allowed` | `OAuth access token has expired` | 要重新登录 |
| — | `403 Subscription quota is insufficient`(虽然字面有 quota) | 账号用不了(token / 供应商配置问题,等多久都不会好) |
| `invalid_request` | `Prompt is too long` | 上下文太长(建议 `/compact` 或交接) |
| `invalid_request` | `Request blocked … (HTTP 403) · the network … isn't allowed` | 断网(VPN / 地区被拦) |

识别放在 **gtree-core**(`interrupt.rs`,纯函数,用 `interrupt_samples/` 里的真实样本测试)。各家 agent 的格式差异走
`HookAdapter::interruption(&self, payload) -> Option<Interruption>`。

**什么时候读**:从不轮询。Stop / StopFailure / Notification 时 hook 本来就会跑一次 `gtree agent-event`;这一次顺带**从上次读到的
位置**读会话记录末尾(最多 64 KB),认出中断就写进状态。界面从 `agent_watch` 的快照里取。

### 各家的信号

| | 进度 | 被迫停下 | 提前告警 | 主动交接 |
|---|---|---|---|---|
| Claude Code | TodoWrite | `StopFailure` | 没找到(只有「已用完」) | MCP |
| Codex | `update_plan` | 还缺样本 | `token_count` 里的 `rate_limits`:`used_percent` / `window_minutes` / `resets_at` / `rate_limit_reached_type` | MCP |
| Antigravity | 会话记录的 `PLANNER_RESPONSE` | Stop 带 `terminationReason: ERROR` | 未知 | MCP |

### 兜底:保证任何 agent 都能交接

1. **进度**:gtree 自己的每轮记录(提问 / 结论 / 文件 / 检查点)对所有 agent 都有;连 hook 都没有时,用终端标题(忙 / 闲)+
   `git diff`。交接说明有什么用什么。
2. **停下**:没有结构化错误时,在它停下 / 退出的那一刻读一次终端最后几行,找常见报错字样(rate limit / quota / 429 /
   unauthorized / 连不上)。认不出就写「看起来停住了」,不猜原因。只读这一次,不轮询。
3. **主动交接**:接了 gtree MCP 的 agent 调 `handoff`;其他的可以跑 `gtree handoff <agent>`;用户随时能点或说。原 agent
   还有额度时,让它自己写交接附言(最准)。

## 决策卡(「换谁接着做」)

出现在终端下方、待处理、桌面通知和手机推送里。内容:

- 手上的事:目标、还剩几步 TODO、停在哪、未提交的文件数。
- 候选:每个已安装的 agent 及其可用状态(是否登录;知道的话写已用额度百分比)。原 agent 那一行按原因写:「等它 17:00 恢复」
  「在它的终端里重新登录」「等网络恢复」—— 选它等于按 Esc。
- 推荐项:可用且有额度的;某个项目里选过一次后,下次推荐同一个。↩ 确认,数字键选择,Esc 关闭。「这个项目以后不再问,直接交给
  X(仍会通知你)」存在偏好 `handoff.auto`(项目根 → agent),和委派的「总是允许」分开。
- agent 主动要求交接,或你说「交给 X」时,推荐项就是点名的那个 —— **你可以在卡上改**。

候选的可用状态:Claude 的登录看 `~/.claude.json` 里的 `oauthAccount`、`.credentials.json` 或 `ANTHROPIC_API_KEY`(不碰钥匙串);
Codex 跑 `codex login status`(3 秒超时)。都缓存 60 秒,只在卡片打开时于后台读取。

**交回**:原 agent 的额度到了恢复时间,gtree 会提示「X 恢复了 · 交回给它?」(当前 agent 须空闲)。

## 交接说明

接手方的第一句话。**有上限(≤ 6 KB)**,由 gtree-core 的纯函数从账本数据拼出(不调模型、不花钱、几毫秒)。开头一句人话说明
原来谁在做、为什么交出来,然后:

```
目标:<第一句真人提问,截断>
后来的要求:<后续真人提问,各一行,最多 N 条>
进展:<最近几轮的结论,截断;更早的只写条数>
TODO:<进度>
现场:未提交的改动 <git diff --stat>;最近检查点 <hash>
最后在做:<最后一轮的结论 / 中断前最后一段回复>
更多细节:调 gtree 的 MCP 工具 task(id=<id>) 看完整时间线;history / recall 照常可用。
<用户或上一位 agent 的附言>
```

按界面语言写成中文或英文(`gtree_net::tr`)。「最后在做」和最后一轮的结论相同时省略。不放 diff 本身 —— 接手方需要时自己跑
`git diff`。

## 挂在任务上的帮手

- 发起方会话属于某个任务时,MCP `open_agent_tab`(以及插件里的 `gtree call open_agent_tab`)会带上 `task`。用户批准、标签开出
  之后记一条 **`delegate`** 事件(agent = 帮手,session = 发起方,detail =「帮手的 worktree: 要它做的事」,截到 300 字节)。
- 帮手标签带 `GTREE_TASK=<id>` **和 `GTREE_TASK_ROLE=assist`**。它的 SessionStart 记一条 **`assist`** 事件,**不**改任务的负责人;
  它的提问和被迫停下也不改负责人和状态(原 agent 还在干活)。是不是帮手按时间线查(`is_helper`),不看环境变量 —— 重启后接回的
  帮手(`--resume` 不带 `GTREE_TASK`)照样认得出。
- 在 `task` 工具和交接说明里,帮手的轮次标上帮手 agent 和它的 worktree;帮手收到的指令不算用户的「后来的要求」。
- 发起方不属于任何任务时(没装 hook、会话 id 认不出),什么都不挂。

## 断了之后接着做

| 中断 | 原 agent 能继续时 | 等不了时 |
|---|---|---|
| gtree 重启 | 会话原位接回,见下文 | — |
| 断网 | Claude Code 自己重试 | 交给别的 agent |
| 额度用完 | 额度恢复时 Claude Code 自己排上「Continue the task…」 | 交给别的 agent,之后再交回 |
| 要重新登录 | 标签提示在那个终端里 `/login` | 交给别的 agent |
| 上下文太长 | 建议 `/compact` | 交接(交接说明本身就是压缩过的上下文) |
| agent 进程没了 / 卡住 | 从历史对话续接 | 把任务(时间线 + 检查点)交给任何 agent |

**重启之后**(`~/.gtree/sessions.json`,运行时每 2 秒写一次;记录带 `busy` 和 `interrupted`):

- 原来**在干活或在等授权**的会话接回后自动接着做。
- 原来**被迫停下**的会话接回但不催 —— 额度或网络还没恢复时发「继续」没用。终端下方出一条提示「重启前做到一半,要接着做吗?」,
  点**接着做**才发消息(走 `say_to_tab`)。你自己在那个标签里打过字或点了关闭,提示就消失;在那之前,再重启也还在。
- 两种行为都受原有的会话恢复设置控制;关掉后只接回标签。
- 终端标题里看不出状态的 agent(Antigravity、Codex)没有 hook 状态时按空闲记,不催。

## 代码位置

```
gtree-core   interrupt.rs   错误记录 → Interruption{kind, resets_at, at}(纯函数 + 样本测试)
             task.rs        Task / TaskEvent 类型;brief() 拼有上限的交接说明
             hook_adapter   各家的 interruption() / TODO 格式
gtree-net    ledger         tasks、task_events;turns.task;tasks_rev 触发器给出 O(1) 签名
             handoff.rs     编排:确定任务 → 审批 → 开标签(GTREE_TASK)→ 记事件
             mcp            工具 handoff、task;open_agent_tab 带上任务
             agent-event    Stop / StopFailure / Notification 时:读末尾、挂任务、记事件
gtree-ui     state/task     任务快照,跟着 agent_watch 已有的节拍发布(不另起轮询)
             views          标签上的中断标记、决策卡
             main.rs        子命令 `gtree handoff`、`gtree task`
             AgentProvider  带首句启动;环境变量 GTREE_TASK;决策卡用的 availability()
```

## 性能规则

这里几乎全是已有事件上的附加记录:

1. **空闲零开销**:不新增轮询。中断识别搭在本来就跑的 hook 进程上;界面的任务快照跟着 `agent_watch` 的节拍,签名没变就不读库。
   唯一的定时器**只在**有任务等恢复时存在,定在最早的恢复时间。
2. **只增量读**:会话记录从上次的偏移读,末尾有上限;TODO 提取并在现有的会话增量索引里。
3. **主线程不碰 IO**:账本读写、`git diff --stat`、拼交接说明都在后台。
4. **内存有上限**:常驻的只有每个开着的任务一行摘要;时间线打开时按页读;交接说明现拼现用。
5. **磁盘有上限**:`task_events` 随 `Ledger::prune_old` 清理(已结束的任务 90 天后)。
6. **用数字验收**:有无这套功能,空闲 CPU 和内存相差在 1% 以内;hook 的 `agent-event` 多花 < 5 ms;打开 1 万条事件的时间线 < 50 ms。

## 未做 / 未决

- 任务时间线界面(现有的每轮列表要先重新设计)。
- 更多 agent 作为接手方(Gemini CLI、Copilot、OpenCode —— 走 ACP 或 hook)。
- Codex 会话记录里额度 / 断网错误的格式(缺样本);Antigravity 被迫停下的细节。
- Claude 的「额度快用完」提前告警 —— 磁盘上还没找到信号。Codex 的 `rate_limits.used_percent` 可以用来做。
