# gtree 与其他 agent 工具的对比

gtree 和其他运行 AI 编程 agent 的工具相比如何。其他产品的信息只取自它们的官网和公开文档，核对日期 2026-12-04。
「未找到」只表示当天在对方文档里没查到，不等于没有这个功能。如有出入，欢迎指正。

## 功能对照

| | **gtree** | **Orca** | **T3 Code** | **Paseo** | **Herdr** | **Rex** |
|---|---|---|---|---|---|---|
| 定位 | 面向 agent 的桌面 Git 客户端 | agent IDE + 机器人 | 编程 agent 控制台 | agent 开发环境 | agent 运行环境(App + TUI) | 面向 agent 的终端 |
| 桌面系统 | macOS(Apple 芯片) | macOS、Windows、Linux | macOS、Windows、Linux | macOS、Windows、Linux | macOS(Apple 芯片)、Linux、Windows | macOS(服务端:Linux、FreeBSD、Windows) |
| 其他客户端 | 手机网页(iOS App 测试中) | iOS、Android | 网页、iOS、Android、CLI | 网页、iOS、Android、CLI | TUI、iPhone/iPad、Android | iOS |
| 许可证 | AGPL-3.0 | MIT | MIT | Apache-2.0 | Apache-2.0 | 免费(据报道);未公开源码 |
| 支持的 agent | Claude Code、Codex、Antigravity;接入框架可扩展更多 | 任何 CLI agent | 10+ 个 + 任何 ACP agent | 9 个 + 更多走 ACP | 约 30 个 | Claude Code、Codex、OpenCode、Pi;任何终端 agent |
| 并行隔离 | Git worktree | worktree、SSH 主机、云 VM | worktree、关联的机器 | worktree | 面板 / 会话(未找到 worktree) | 面板(未找到 worktree) |
| **两个 agent 改同一个文件,动手*之前*就告诉它们** | ✅ 跨 worktree 和同一 worktree 都管;agent 自己商量谁先 | 未找到 | 未找到 | 未找到 | 未找到 | 未找到 |
| agent 之间委派 | ✅ | ✅ 编排 | ✅ `delegate_task` | ✅ | ✅ agent 互相发话 | ✅ agent 能启动 / 发消息给别的 agent |
| **每次委派都要你批准** | ✅ 必须(可设「这个项目总是允许」) | 未找到(有决策关卡) | 未找到(只有连新机器时要批准) | 未找到 | 未找到 | 未找到 |
| 撤销任意一轮 | ✅ 每轮存检查点,可恢复 | 未找到 | ✅ 回退 / 检查点回滚 | 未找到 | 未找到 | 未找到 |
| agent 等你时的待处理 / 通知 | ✅ 待处理列表、系统通知、Dock 角标、手机推送 | ✅ 铃铛、Dock 角标、手机 | ✅ 手机推送、实时活动 | 部分:编排方会收到通知;推送 ? | ✅ | ✅ 富通知 |
| **同一个会话:电脑上是真终端,手机上是聊天视图** | ✅ | 部分:聊天 / 终端可切换 | 各端都是聊天线程 | ? | 各端都是终端 | 各端都是终端 |
| 远程机器 / SSH | 🚧 开发中:在自己的几台电脑之间派活,以及 24 小时在线的云电脑(gtree Cloud) | ✅ SSH、远程服务器、云 VM | ✅ SSH、关联的机器 | ✅ SSH、远程守护进程、Docker | ✅ 一个窗口管多台 SSH 机器 | ✅ Rex Server、SSH、Tailscale |
| Git:diff / 提交 / PR | ✅ 完整客户端:提交图、暂存、部分提交、冲突、MR | ✅ diff、提交与 PR 草稿、CI 反馈 | ✅ diff、提交、推送、PR 审阅、issue | ✅ diff、提交、PR | 未找到 | 未找到 |
| 在 AI 的 diff 上逐行批注、发回给 agent | ❌ 还没有 | ✅ | ✅ | ? | 未找到 | 未找到 |

## gtree 的不同之处

- **撞车之前就知道。** gtree 跟踪每个 worktree 里每个 agent 在改哪些文件，两个 agent 共用一个 worktree 也算。两个 agent 碰到同一个文件时，双方都会被告知对方是谁、在做什么，然后自己商量谁先。不用等到合并时才发现。
- **委派要你点头。** agent 可以把任务交给另一个会话(Claude Code、Codex 或 Antigravity,在另一个 worktree),但要你在电脑或手机上批准后才会开工。
- **一个会话，两种看法。** agent 原样跑在 Mac 上的真终端里。手机上看的是同一个正在跑的会话，排成聊天的样子，回答按钮和终端里的真实提示一一对应。

## 别人领先的地方

- **支持的 agent 更多。** Orca 能跑任何 CLI agent;T3 Code、Paseo、Herdr 列出 9 到 30 个，另外还支持 ACP。gtree 目前深度接入三个(Claude Code、Codex、Antigravity),通过接入框架继续增加。
- **平台更多。** Orca、T3 Code、Paseo、Herdr 都支持 Windows 和 Linux。gtree 只支持 Apple 芯片的 macOS。
- **远程机器(眼下)。** 其余五个现在就能驱动别的机器上的 agent(SSH、远程服务器;Orca 还能用云 VM)。gtree 目前只在本机 Mac 上跑 agent;在自己的几台电脑之间派活、24 小时在线的云电脑正在开发。
- **应用商店里的原生手机 App。** Orca、T3 Code、Paseo、Herdr 都有 iOS 和 Android App,Rex 有 iOS App。gtree 目前用手机网页,iOS App 还在测试。
- **审阅 AI 的 diff。** Orca 和 T3 Code 能在 diff 的行上写批注，再一次性发回给 agent。gtree 还没有这个功能。
- **桌面之外。** Orca 的机器人能从 Slack、Linear、GitHub 接活。T3 Code 能盯着 PR,检查失败时叫醒 agent。Paseo 有 SDK 和 Docker 镜像。Herdr 和 Rex 在你断开后会话照样跑,Herdr 退出 App 后也照样跑。
- **许可证。** MIT 和 Apache-2.0 比 gtree 的 AGPL-3.0 宽松。

## 什么时候选别的

- **Orca:** 想用任意 CLI agent、要 Windows / Linux、云 VM,或者想让机器人从 Slack / Linear / GitHub 接活。
- **T3 Code:** 偏好在电脑、网页、手机上都用聊天界面，要接很多家 agent,还要完善的 PR / issue 工具。
- **Paseo:** 想要能自托管、能写脚本控制的守护进程(CLI、SDK、Docker),从任何设备操作。
- **Herdr:** 习惯待在终端里，想要 tmux 那样轻的运行环境，或者要在多台 SSH 机器上跑 agent。
- **Rex:** 想要一个快、会话不断的 agent 终端，换机器也能接着用。

## 来源(核对于 2026-12-04)

- gtree:[README](../README.zh-CN.md)、[status](status.md)、[agent network](agent-network.md)、[handoff](handoff.md)、[mobile](mobile.md)
- Orca:https://github.com/stablyai/orca · https://orca.dev/docs/cli/orchestration · https://orca.dev/docs/review/annotate-ai-diff · https://orca.dev/docs/notifications · https://orca.dev/docs/cli/worktree-checkpoints
- T3 Code:https://github.com/pingdotgg/t3code · `docs/user/` 下的 [subagents](https://github.com/pingdotgg/t3code/blob/main/docs/user/subagents.md)、[remote-access](https://github.com/pingdotgg/t3code/blob/main/docs/user/remote-access.md)、[source-control](https://github.com/pingdotgg/t3code/blob/main/docs/user/source-control.md)、[diffs](https://github.com/pingdotgg/t3code/blob/main/docs/user/diffs.md)、[composer](https://github.com/pingdotgg/t3code/blob/main/docs/user/composer.md)、[mobile-notifications](https://github.com/pingdotgg/t3code/blob/main/docs/user/mobile-notifications.md)、[thread-sidebar](https://github.com/pingdotgg/t3code/blob/main/docs/user/thread-sidebar.md)
- Paseo:https://github.com/getpaseo/paseo(README、LICENSE、`public-docs/` 里的 orchestration、connectivity、mcp)· https://paseo.sh
- Herdr:https://github.com/herdrdev/herdr(原 ogulcancelik/herdr)· https://herdr.dev · https://herdr.dev/docs/agents/ · https://herdr.dev/tui/docs/
- Rex(Superlogical):https://www.superlogical.com/rex · https://www.superlogical.com/rex/docs/ · https://www.superlogical.com/rex/docs/automate/agent-skill
