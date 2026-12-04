# gtree × Claude Code integration

> 中文版: [README.zh-CN.md](README.zh-CN.md)

When you run AI in several worktrees at once, the hard part isn't "what did it change" but **"what is it doing right now,
is it stuck"** — especially when one terminal sits waiting for you to approve something while you're looking at another
window.

This integration turns every Claude Code session into live status in gtree: working (and on which file / command),
waiting for you, or idle — on the sidebar row, the terminal tab and the Inbox.

At the end of every turn it also records the turn: your prompt, the agent's last reply and the files it changed (saved as
a checkpoint that doesn't touch your branches or index). **AI changes** shows which turn broke something, and you can
restore it.

## Install (recommended: in the app)

Open gtree → Settings (⌘,) → **Agents** → **Connect Claude Code**. It explains why and what will change; afterwards you
can see which hooks are registered, turn individual hooks off (a disabled hook says which feature stops working, and stays
off when you reinstall), change the install location, and check that MCP is registered. The app can live anywhere and be
moved without reinstalling: hooks and MCP call the fixed entry point `~/.gtree/bin/gtree`, which gtree points at itself on
every launch.

From the command line (scripts / advanced users), same effect:

```bash
gtree install-claude                 # install to the recorded location (default ~/.claude/gtree)
gtree install-claude --dir <path>    # install somewhere else; entries and scripts at the old location are removed
gtree install-claude --no-mcp        # leave Claude's MCP config alone
gtree uninstall-claude               # uninstall
```

It will:

1. create the fixed entry point `~/.gtree/bin/gtree` and, in the install directory, `agent-hook.sh`,
   `session-context.sh` and `edit-guard.sh`, which call it;
2. merge gtree's hook entries into `~/.claude/settings.json` (backed up first as `settings.json.gtree.bak`; if
   settings.json isn't valid JSON, nothing is changed);
3. register the `gtree` MCP server (user scope) so agents can see and ask other agents;
4. remove the snapshot prompt that older versions appended to `~/.claude/CLAUDE.md` (the `<!-- gtree-snapshot -->`
   block) — turns are now recorded by the Stop hook.

Installed locations and disabled hooks are stored under `claude_integration` in `~/.gtree/settings.json`. Restart Claude
Code sessions for it to take effect. For a manual setup see [`settings.example.json`](./settings.example.json).

## Registered hooks, and why

| Event | matcher | Script | Purpose |
|---|---|---|---|
| `SessionStart` | — | agent-hook | Session appears in gtree |
| `SessionStart` | — | session-context | Injects a short briefing: who else is working, where the last session on this worktree stopped, reusable worktrees |
| `UserPromptSubmit` | — | agent-hook | "Thinking"; records the prompt |
| `UserPromptSubmit` | — | edit-guard | Delivers messages other sessions left while this one was idle |
| `PreToolUse` | `Edit\|Write\|MultiEdit\|NotebookEdit\|Bash\|Task` | agent-hook | "Working", showing which file / command; records which session edits which file |
| `PreToolUse` | `Edit\|Write\|MultiEdit\|NotebookEdit` | edit-guard | **Collision warning before editing**: if another live session in the same worktree changed this file since you last did (within 30 minutes), `additionalContext` tells the agent to re-read it and ask you how to split the work. Warns only — never blocks or touches permissions |
| `PreToolUse` | `Bash` | edit-guard | When the agent runs `git worktree add` and the repo has idle worktrees, stops it once and lists them for reuse |
| `PreToolUse` | `mcp__gtree__read_message` | edit-guard | Before a teammate's message is read, Claude Code asks you to confirm |
| `PostToolUse` | `Bash` | edit-guard | Attributes files changed by shell commands (by mtime); delivers messages; recognizes errors caused by another session's half-finished file |
| `Notification` | — | agent-hook | "**Waiting for you**" + notification — approvals, questions, idle reminders |
| `Stop` | — | agent-hook | Back to idle; records the turn and takes a checkpoint in the background |
| `Stop` | — | edit-guard | If someone is waiting for this session's reply, hold the stop once so it reads that first |
| `StopFailure` | — | agent-hook | The turn ended on an API error (quota, network, sign-in): records why and when it resumes |
| `SessionEnd` | — | agent-hook | Clears the state |

`PreToolUse` deliberately **doesn't use `*`**: only tools that edit files or run commands matter. Calling back for
Read/Grep too would be wasted — in tool-heavy sessions that's dozens of extra process spawns per turn.

Why collision warnings only cover **the same worktree**: two sessions in one worktree share a directory with no git
isolation, so editing the same file silently overwrites each other without even a merge conflict. Overlaps across
worktrees surface as conflicts at merge time.

## It won't disrupt your conversation

The hook scripts follow three rules:

1. **Always a valid response**: whatever happens (gtree not installed, binary deleted, crashed, hung, bad output), Claude
   receives a valid pass-through response. gtree is called with a time limit, and its output is checked before being
   passed on;
2. exit code is always 0 and nothing goes to stderr; `gtree agent-event` / `edit-guard` / `session-context` return 0 on any
   input;
3. scripts only forward the payload — all logic lives in gtree, so changing logic means rebuilding, not reinstalling.

A call costs about 8 ms (one process start + one small JSON write).

**Coexisting with other tools**: install / uninstall only touch gtree's own entries (identified by the full path of a
gtree script in any directory gtree was installed to). Hooks registered by you or other tools in the same settings.json
are left alone. Installing again doesn't duplicate entries.

## Where data lives

- Agent state: `<common_dir>/gtree/agent-<key>.json`, written atomically.
- Per-turn records: the `turns` table in `~/.gtree/gtree.db`; changes are checkpoints in the repo at
  `refs/gtree/agent/<session>`. Sessions that ended more than 30 days ago are pruned with their checkpoints.
- (Old versions) workspace snapshots: `<common_dir>/gtree/snap-<key>.json`, no longer written.

All local — **no network, no open ports**. The parts inside a repository disappear with its `.git`. Events are written
even when gtree isn't running and show up once it is.

## Uninstall

Settings → Agents → **Disconnect**, or `gtree uninstall-claude`: removes gtree's hook entries (including ones left at a
previous location), scripts (and the directory if it ends up empty) and the MCP registration, backing up settings.json
first.
