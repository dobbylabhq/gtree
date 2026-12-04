# gtree × Claude Code 集成

并行开多个 worktree 跑 AI 时,最难受的不是"它改了什么",而是**"它现在在干嘛、
卡住没有"** —— 尤其是某个终端停在等你按 y 授权,而你正盯着另一个窗口。

这个集成让每个 worktree 上的 Claude Code 变成工作台卡片上的一行状态:

```
● feat-login   [git-branch feat/login]  [Claude · 执行中 · 编辑 src/auth.rs]   3 处未提交
○ feat-search  [git-branch feat/search] [Claude · 等待你 · 需要 Bash 授权]     干净
○ hotfix       [git-branch hotfix/500]  [Claude · 空闲]                        1 处未提交
```

并且每轮结束自动记下这一轮:你的提问、它最后的回复、改了哪些文件(存成检查点,
不动你的分支和暂存区)—— 在「时间线」tab 能直接看到"哪一轮把代码改坏了",一键恢复。

## 安装(推荐在 app 里)

打开 gtree → 设置(⌘,)→ **Claude Code 集成** →「安装」。那里会写明为什么要装、会改动什么,
装完能看到注册了哪些 hook、单条开关(关掉的会写明哪项功能失效,重装保持关闭)、换安装位置、
看 MCP 有没有注册上。app 放在哪都行、挪了位置也不用重装:hook 和 MCP 调的是固定入口
`~/.gtree/bin/gtree`,gtree 每次启动会把它指向自己。
没装时工作台顶部有一条提示,点「去设置」直达。

命令行(脚本 / 高级用户)效果相同:

```bash
gtree install-claude                 # 装到记录里的位置(默认 ~/.claude/gtree)
gtree install-claude --dir <path>    # 换个位置装;旧位置的条目与脚本一并清掉
gtree install-claude --no-mcp        # 不动 claude 的 MCP 配置
gtree uninstall-claude               # 卸载
```

它会:

1. 生成固定入口 `~/.gtree/bin/gtree`(转去执行当前的 gtree),在安装目录生成调用它的
   `agent-hook.sh`、`session-context.sh` 和 `edit-guard.sh`;
2. 把 8 条 hook 合并进 `~/.claude/settings.json`(先备份成 `settings.json.gtree.bak`;settings.json
   不是合法 JSON 时拒绝改动);
3. 在 SessionStart 挂上下文注入、注册 MCP 服务(看 / 问别的 agent);
4. 删掉旧版本往 `~/.claude/CLAUDE.md` 追加的快照 prompt(`<!-- gtree-snapshot -->` 那段)——
   每轮的记录现在由 Stop hook 自动做,不用 agent 再跑命令。

装过的目录、关掉的 hook 记在 `~/.gtree/settings.json` 的 `claude_integration`。
重启 Claude Code 会话即生效。手动安装见 [`settings.example.json`](./settings.example.json)。

## 注册了哪些事件,为什么

| 事件 | matcher | 作用 |
|---|---|---|
| `SessionStart` | — | 会话上线,卡片出现 |
| `UserPromptSubmit` | — | 进入「思考中」,记下这轮的 prompt |
| `PreToolUse` | `Edit\|Write\|MultiEdit\|NotebookEdit\|Bash\|Task` | 进入「执行中」,显示在改哪个文件 / 跑什么命令;改文件的顺带记下「哪个会话改了哪个文件」 |
| `PreToolUse`(`edit-guard.sh`)| `Edit\|Write\|MultiEdit\|NotebookEdit` | **改文件前的撞车提醒**:同一个 worktree 里另一个还活着的会话在「你上次改它之后」改过这个文件(30 分钟内),就用 `additionalContext` 提醒 agent 先重新读一遍、同一处先问用户分工。只提醒,不拦、不碰权限 |
| `Notification` | — | 进入「**等待你**」并推系统通知 —— 授权、澄清、闲置提醒 |
| `Stop` | — | 回到「空闲」,并在后台记下这一轮 + 打检查点 |
| `SessionEnd` | — | 清除状态,卡片上不再挂着 |

`PreToolUse` 特意**不用 `*` 全匹配**:只关心会改文件、跑命令的工具。Read/Grep
也回调一次纯属浪费 —— 工具密集的会话里这是每轮几十次 fork 的差别。

为什么只管**同一个 worktree**:同一个工作区里的两个会话共用一个目录、没有 git 隔离,改同一个文件会当场
互相覆盖,连合并冲突都不会有;跨 worktree 的重叠到合并时 git 自然会说,告诉 agent 也做不了什么。

## 它不会打扰你的对话

hook 脚本只有 5 行,遵守三条约束:

1. **先 `printf '{}'` 再干活** —— 无论后面发生什么(gtree 没装、二进制被删、
   磁盘满),Claude 拿到的都是合法响应;
2. 全程 `|| true` + `exit 0`,`gtree agent-event` 本身也**永远返回 0**;
3. 脚本只转发 payload,判断逻辑全在 gtree 里 —— 改逻辑重新编译即可,不用重装。

单次开销约 8ms(一次进程启动 + 一次小 JSON 写盘)。

**和别的工具共存**:安装 / 卸载只清理并重装自己的条目(判据是 command 指向装过的任一
安装目录里的 gtree 脚本,按完整脚本路径认),不碰你或其他工具注册在同一份
settings.json 里的 hook。重复安装不会叠加。

## 数据存在哪

- agent 状态:`<common_dir>/gtree/agent-<key>.json`,每个 worktree 一份,原子写。
- 每一轮的记录:`~/.gtree/gtree.db` 的 `turns` 表;改动是仓库里的检查点
  `refs/gtree/agent/<会话>`。30 天前结束的会话连同检查点一起清掉。
- (旧版)工作区快照:`<common_dir>/gtree/snap-<key>.json`,已不再新增。

都在本机,**不走网络、不开端口**;仓库里的部分随 `.git` 一起消失。GUI 侧在既有的 1.5s 轮询里顺路读回(先比目录 mtime 签名,没变
不解析)。gtree 没开时事件照样落盘,开了就能看到。

## 卸载

设置 → Claude Code 集成 →「卸载」,或 `gtree uninstall-claude`:删掉 gtree 的 hook 条目
(包括换位置前留下的)、脚本(目录空了连目录删)和 MCP 注册,改 settings.json 前同样先备份。
