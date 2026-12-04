#!/bin/sh
# gtree agent hook —— 把 Claude Code 的生命周期事件转成 gtree 工作台上的可见状态。
#
# 三条设计约束(改这个脚本前先读):
#   1. **先 printf '{}' 再干活**:无论后面发生什么(gtree 没装、二进制被删、
#      磁盘满),Claude 拿到的都是一个合法响应,对话不会被打断。
#   2. 全程 `|| true` + `exit 0`:观测工具把被观测者搞挂是不可接受的。
#   3. 脚本只转发 payload,不做任何判断:事件到状态的映射逻辑全在 gtree 里,
#      调整逻辑重新编译即可,不必重装 hook。
#
# 安装:在 gtree 的 设置 → Claude Code 集成 里点「安装」,或跑 `gtree install-claude`
# (会生成本脚本的副本到安装目录,默认 ~/.claude/gtree/,并注册好全部事件);
# 手动安装见 settings.example.json。

printf '{}\n'
payload=$({ command -p cat 2>/dev/null || cat; })
[ -n "$payload" ] || exit 0

# 需要 gtree 在 PATH;否则把下面换成绝对路径
printf '%s' "$payload" | gtree agent-event >/dev/null 2>&1 || true
exit 0
