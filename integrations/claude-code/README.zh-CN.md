# gtree × Claude Code 集成

> English: [README.md](README.md)

同时在几个 worktree 里跑 AI 时,难的不是「它改了什么」,而是**「它现在在干嘛、卡住没有」**—— 尤其是某个终端停在等你授权,
而你正看着另一个窗口。

这个集成把每个 Claude Code 会话变成 gtree 里的实时状态:在干活(改哪个文件 / 跑什么命令)、在等你、空闲 —— 显示在侧栏的行、
终端标签和待处理里。

每轮结束时还会记下这一轮:你的提问、agent 最后的回复、改过的文件(存成不碰你分支和暂存区的检查点)。**AI 改动**里能看出
哪一轮改坏了东西,并且可以恢复。

## 安装(推荐在 App 里)

打开 gtree → 设置(⌘,)→ **Agent** → **连上 Claude Code**。那里会说明为什么、会改动什么;装好后能看到注册了哪些 hook、
单独关掉某条(关掉的会写明哪项功能失效,重装后保持关闭)、换安装位置、确认 MCP 已注册。App 放在哪都行,挪了也不用重装:
hook 和 MCP 调的是固定入口 `~/.gtree/bin/gtree`,gtree 每次启动都会把它指向自己。

命令行(脚本 / 高级用户)效果相同:

```bash
gtree install-claude                 # 装到记录里的位置(默认 ~/.claude/gtree)
gtree install-claude --dir <path>    # 换个位置装;旧位置的条目和脚本一并删掉
gtree install-claude --no-mcp        # 不动 Claude 的 MCP 配置
gtree uninstall-claude               # 卸载
```

它会:

1. 生成固定入口 `~/.gtree/bin/gtree`,并在安装目录生成调用它的 `agent-hook.sh`、`session-context.sh` 和 `edit-guard.sh`;
2. 把 gtree 的 hook 条目合并进 `~/.claude/settings.json`(先备份为 `settings.json.gtree.bak`;settings.json 不是合法 JSON 时不做任何改动);
3. 注册 `gtree` MCP 服务(用户级),让 agent 能看、能问别的 agent;
4. 删掉旧版本追加在 `~/.claude/CLAUDE.md` 里的快照提示(`<!-- gtree-snapshot -->` 那段)—— 每轮记录现在由 Stop hook 完成。

装过的位置和关掉的 hook 记在 `~/.gtree/settings.json` 的 `claude_integration` 下。重启 Claude Code 会话后生效。
手动配置见 [`settings.example.json`](./settings.example.json)。

## 注册了哪些 hook,为什么

| 事件 | matcher | 脚本 | 作用 |
|---|---|---|---|
| `SessionStart` | — | agent-hook | 会话出现在 gtree 里 |
| `SessionStart` | — | session-context | 注入一段简短说明:还有谁在干活、这个 worktree 上一个会话停在哪、哪些 worktree 可以复用 |
| `UserPromptSubmit` | — | agent-hook | 进入「思考中」;记下提问 |
| `UserPromptSubmit` | — | edit-guard | 送达这个会话空闲时别的会话留的话 |
| `PreToolUse` | `Edit\|Write\|MultiEdit\|NotebookEdit\|Bash\|Task` | agent-hook | 进入「执行中」,显示在改哪个文件 / 跑什么命令;记下哪个会话改了哪个文件 |
| `PreToolUse` | `Edit\|Write\|MultiEdit\|NotebookEdit` | edit-guard | **改文件前的撞车提醒**:同一 worktree 里另一个还活着的会话在你上次改之后(30 分钟内)改过这个文件,就用 `additionalContext` 提醒 agent 先重新读、再问你怎么分工。只提醒,不拦、不碰权限 |
| `PreToolUse` | `Bash` | edit-guard | agent 要跑 `git worktree add` 而仓库里有空闲的 worktree 时,拦一次并列出来供复用 |
| `PreToolUse` | `mcp__gtree__read_message` | edit-guard | 读队友的留话前,Claude Code 先请你确认 |
| `PostToolUse` | `Bash` | edit-guard | 按 mtime 认领 shell 命令改过的文件;送达留话;认出「被另一个会话改到一半的文件挡住」的报错 |
| `Notification` | — | agent-hook | 「**在等你**」+ 通知 —— 授权、提问、闲置提醒 |
| `Stop` | — | agent-hook | 回到空闲;在后台记下这一轮并打检查点 |
| `Stop` | — | edit-guard | 有人在等这个会话回话时,拦一次停止,让它先看 |
| `StopFailure` | — | agent-hook | 这一轮因 API 错误结束(额度、网络、登录):记下原因和恢复时间 |
| `SessionEnd` | — | agent-hook | 清除状态 |

`PreToolUse` 特意**不用 `*`**:只有改文件、跑命令的工具才有用。Read / Grep 也回调纯属浪费 —— 工具密集的会话里每轮会多起几十个进程。

撞车提醒为什么只管**同一个 worktree**:一个 worktree 里的两个会话共用目录、没有 git 隔离,改同一个文件会悄悄互相覆盖,
连合并冲突都没有。跨 worktree 的重叠在合并时会以冲突的形式出现。

## 不会打扰你的对话

hook 脚本遵守三条规则:

1. **永远给出合格的响应**:无论发生什么(gtree 没装、二进制被删、崩溃、卡住、输出不对),Claude 拿到的都是合格的放行响应。
   调 gtree 有时限,它的输出先校验再转交;
2. 退出码恒为 0,不写 stderr;`gtree agent-event` / `edit-guard` / `session-context` 对任何输入都返回 0;
3. 脚本只转发 payload —— 逻辑都在 gtree 里,改逻辑只需重新编译,不用重装。

单次约 8 ms(一次进程启动 + 一次小 JSON 写盘)。

**和其他工具共存**:安装 / 卸载只动 gtree 自己的条目(按 gtree 装过的任一目录里 gtree 脚本的完整路径识别)。你或其他工具在同一份
settings.json 里注册的 hook 原样保留。重复安装不会叠加条目。

## 数据存在哪

- agent 状态:`<common_dir>/gtree/agent-<key>.json`,原子写入。
- 每轮记录:`~/.gtree/gtree.db` 的 `turns` 表;改动是仓库里的检查点 `refs/gtree/agent/<会话>`。结束超过 30 天的会话连同检查点一起清掉。
- (旧版)工作区快照:`<common_dir>/gtree/snap-<key>.json`,已不再写入。

全在本机 —— **不走网络、不开端口**。仓库里的那部分随 `.git` 一起消失。gtree 没开时事件照样写入,开了就能看到。

## 卸载

设置 → Agent → **断开**,或 `gtree uninstall-claude`:删掉 gtree 的 hook 条目(包括旧安装位置留下的)、脚本(目录空了连目录一起删)
和 MCP 注册,改 settings.json 前同样先备份。
