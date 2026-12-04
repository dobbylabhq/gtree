#!/bin/sh
# gtree 内置插件「委派」:请用户批准 → 在目标 worktree 开一个 agent 标签干活 → 等它做完 → 把结论交回。
#
# 想改流程(比如做完自动跑测试、一次派给好几条线),把这个目录复制到 ~/.gtree/plugins/delegate/ 再改,
# 同名的用户插件会顶替内置的。
#
# gtree 怎么调插件:
#   - 参数以环境变量给出:GTREE_ARG_<参数名大写>(这里是 WORKTREE / TASK / AGENT / WAIT),整份 JSON 在 GTREE_ARGS_JSON;
#   - 基础能力用 `gtree call <工具> 键=值 …`(open_agent_tab / wait_tab_idle / send_to_tab / request_approval …);
#     `--get <字段>` 只打印结果里的那个字段;失败时退出码非 0、原因在 stderr;
#   - stdout 就是交回给 agent 的结果;GTREE_LANG 是 zh 或 en。
set -e

agent="${GTREE_ARG_AGENT:-claude}"
tab=$(gtree call open_agent_tab --get tab worktree="$GTREE_ARG_WORKTREE" task="$GTREE_ARG_TASK" agent="$agent")

if [ "${GTREE_ARG_WAIT:-true}" = "false" ]; then
  if [ "$GTREE_LANG" = "zh" ]; then
    echo "用户批准了,已在 $GTREE_ARG_WORKTREE 开了标签 $tab 开始干活。要结论时调 wait_tab_idle(target=\"$tab\", worktree=\"$GTREE_ARG_WORKTREE\")。"
  else
    echo "Approved; opened tab $tab in $GTREE_ARG_WORKTREE and it has started. For the conclusion call wait_tab_idle(target=\"$tab\", worktree=\"$GTREE_ARG_WORKTREE\")."
  fi
  exit 0
fi

exec gtree call wait_tab_idle target="$tab" worktree="$GTREE_ARG_WORKTREE" minutes=30
