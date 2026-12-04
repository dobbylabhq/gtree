# Agent network

> 中文版: [agent-network.zh-CN.md](agent-network.zh-CN.md)

Design notes: why the agent network exists, what it is, and the rules it follows. Implementation details live in
[architecture.md](architecture.md) ("Agent network" and "Delegation and agent plugins").

## The problem

A user has several projects open, each with a few worktrees, and the projects depend on each other (a website calls a
backend API, an app uses a shared crate). Each worktree may have its own agent running.

Without gtree these agents can't see each other: the agent changing the login API in `backend` doesn't know someone is
changing the caller in `website`, and a new session doesn't know how far the previous one on this branch got or what it
tried. `git log` only has results, not intent or process.

Goal: **with gtree installed, agents get eyes** — they can see what agents in other projects and worktrees are doing,
ask them questions and delegate work to them; and the user sees all of it in one place and can **start work from any
worktree**.

## Decisions

| # | Decision | Why |
|---|---|---|
| 1 | Asking another agent goes to a **fork of its session**, not the agent itself | It may be busy, or the user may be talking to it. The fork answers with its full context and is thrown away |
| 2 | Looking and asking are allowed automatically; **delegating needs the user's approval** | Looking/asking are read-only. Delegation costs money and changes code — five agents dispatched at midnight must be stoppable |
| 3 | The view is a **map** (project → worktree → agent); any worktree on it can start a new session or ask the agent there | gtree is a place to start work, not only an observer |
| 4 | **No vector index** as the foundation: structured relations + text search in local SQLite | Agents need precise pointers (who is changing which file, and why), not "roughly similar"; code changes daily, so a vector index is always stale |
| 5 | **gtree doesn't think** | Splitting tasks and choosing whom to ask is the originating agent's job. If gtree decided, it would fight the agent for the wheel and nobody could tell who made a decision |

## Concepts

- **Project**: a repository added to gtree (the sidebar's Projects).
- **Worktree**: one line of work in a project.
- **Agent**: an agent session in a worktree. Sessions started in gtree's embedded terminal are fully managed (gtree owns
  the terminal); sessions the user started in another terminal can be looked at and asked (the transcript is on disk), but
  not delegated to.
- **Dependency edge**: detected automatically from manifests (Cargo `path` / `git` dependencies; npm `file:` / `link:`
  dependencies and package names; Go `require` / `replace`) or declared by the user ("website calls backend's API").
- **Chain**: the call tree of one collaboration. Whoever you are talking to is the root; when it looks at / asks /
  delegates to others, children grow beneath it. Several chains can exist at once.

## Three actions

| Action | Mechanism | Disturbs the other agent | Cost |
|---|---|---|---|
| **Look** | Query the ledger and git: which project/branch the other agent is on, what it is doing, which files it touched | No | ~0, no model call |
| **Ask** | `claude -p --resume <their session> --fork-session "<question>" --output-format json`; take the answer, discard the fork | No | One model call |
| **Delegate** | Open a new, visible agent tab in the target worktree for this task (after the user approves) | No | A full task |

Verified behaviour of asking: the fork answers correctly from the original session's context; the original session's
transcript is unchanged (same line count and hash); the JSON answer includes `result` / `session_id` / `total_cost_usd` /
`usage` and hits the prompt cache. Each ask leaves a fork transcript behind, so gtree records fork ids in the ledger and
keeps them out of the normal conversation list.

Asking works with Claude Code sessions (it relies on `claude --fork-session`). Note: `claude -p` usage is billed separately
from a Claude subscription's interactive quota.

## The view (Inbox)

The first screen answers "is anything waiting for me, and if not, what are my agents doing": waiting for you / worth a
look / working now. Rows are clickable and open that session; agent-to-agent traffic (who is asking whom, who left whom a
message, who delegated what) hangs under the row it concerns, and the answer to a question you asked expands in place.

Below it, **Project map** shows projects (connected by dependency edges) → worktrees → agents, with live lines for
conversations in progress. Pan and zoom like a map (pinch / ⌘+scroll around the pointer, double-click empty space to fit).
Click any worktree to start working there:

- **New session**: opens an agent tab there with your text as the first message; it becomes the root of a new chain.
- **Ask the AI here**: asks a fork of the existing session; the agent itself is not interrupted.

"Take a look" jumps to the session: sessions in gtree's terminals switch to that tab; sessions in other terminals open
as a read-only replay (activating another app's window would need the Automation permission, which gtree doesn't ask for).

## gtree's role

**Not an agent — the agents' operating system, switchboard and flight recorder.**

| Role | What it does | Why only gtree can |
|---|---|---|
| Registry | Knows the projects, worktrees, agent processes, and which process is which session | gtree spawned the processes (owns the PTY) and receives session ids from hooks |
| Switchboard | Agents don't talk directly; everything goes through gtree's MCP tools | An agent could run `claude -p` itself, but wouldn't know the other session's id, and nobody could see or control it |
| Gatekeeper | Approval, depth limit, concurrency limit, no recursive asking, not interrupting a busy agent | Rules can only be enforced at a central point |
| Recorder | Every look / ask / delegation is written to the ledger | Source for the map and for looking back |
| Window | Draws the process so a human can step in at any time | Users should see how it works underneath |

gtree does **not** split tasks, choose whom to ask, store code (that's git), or summarize with its own model.

## Data: local SQLite ledger

`~/.gtree/gtree.db`, WAL mode (the hook subprocess `gtree agent-event` and the GUI write concurrently; a single insert takes
milliseconds, so hooks never stall the conversation). rusqlite bundled; local only.

| Table | Contents | Source |
|---|---|---|
| projects | Registered projects (root, name) | Opened repositories; MCP and hooks register unknown ones |
| deps | Dependency edges (automatic / manual) | Manifest scan + user declarations |
| events | Append-only: session start/end, prompts, state changes | Hooks |
| edits | Which session edited which file, for collision warnings | Hooks |
| links | Edges of a chain: who looked at / asked / delegated to whom, question, answer, duration, cost, status, fork session id | MCP calls |
| turns | One row per turn: prompt, summary, files, checkpoint, task | Stop hook |
| tasks / task_events | Tasks and their timelines (see [handoff.md](handoff.md)) | Hooks + handoff |

Most of the ledger is an index over things that can be rebuilt (transcripts, git). Data that exists only in gtree: handoff
summaries, task timelines, questions and answers on chains, manual dependency edges.

Hook events are appended to the ledger in addition to the per-worktree agent state files, which the UI still reads.
Projects are registered when opened; MCP and hooks register unknown projects on the fly. Every "look" MCP call is also
recorded, so "who is looking at whom" is visible too.

## Interfaces

**MCP (agents ask; primary channel)** — `gtree mcp` (stdio), registered when you connect an agent:

| Tool | Action | Approval |
|---|---|---|
| `who_is_working(project?)` | Look: which agents are working, on what | Automatic |
| `who_touches(path)` | Look: who is changing this file (including projects that depend on it) | Automatic |
| `project_deps(project?)` | Look: what this project depends on and what depends on it | Automatic |
| `history(worktree?)` | Look: previous turns and handoff summaries on a worktree | Automatic |
| `recall(query)` | Search earlier turns across projects | Automatic |
| `ask(worktree, question)` | Ask: answered by a session fork | Automatic |
| `tell` / `read_message` / `wait_reply` | Leave a message for another session and read replies | Automatic |
| `handoff` / `task` | Hand the current task to another agent; read a task's timeline (see [handoff.md](handoff.md)) | **Handoff needs approval** |
| `open_agent_tab`, `send_to_tab`, `wait_tab_idle`, `read_tab_result`, … | Building blocks for delegation (the built-in `delegate` plugin combines them) | **Opening a tab and sending text need approval** |

There is also a set of simulator tools (`sim_*`, listed only when Xcode is installed); see architecture.md ("Built-in iOS
simulator").

**Hooks (passive; supporting channel)**: `SessionStart` injects only the few items relevant to this session (filtered by
dependency edges and file overlap) — more would distract the agent.

## Memory

- **Every turn**: on Stop, `gtree agent-event` spawns a detached `gtree checkpoint` (so Claude isn't held up), which records
  the turn in `turns`: the full prompt, a **handoff summary** (the agent's last text reply from the transcript — no extra
  model call), the files touched, and a checkpoint.
- **Checkpoints**: taken only if the worktree changed since the last checkpoint (or HEAD). Using a temporary
  `GIT_INDEX_FILE`: `read-tree HEAD` → `add -u` → add untracked files under 1 MB → `write-tree` → `commit-tree`, stored at
  `refs/gtree/agent/<session>`. **The user's index, branches and log are never touched** (covered by tests). Checkpoints of
  a session chain together; if the user committed in between, the chain restarts from the new HEAD. Sessions that ended
  more than 30 days ago are pruned together with their refs.
- **For new sessions**: SessionStart injects "the previous session on this worktree: what it was asked, what it said last,
  which files it touched, and where its checkpoint is (`git diff HEAD refs/gtree/agent/<session>`)".
- **For agents**: `history` lists turns by session; `recall` searches earlier turns across projects (multi-word AND, using
  LIKE rather than FTS5 — the data is small and FTS5's default tokenizer doesn't split Chinese).
- **For humans**: the History graph's "Agent" toggle (on by default) adds checkpoint refs from the last 3 days as lanes
  growing from HEAD, labelled with the session id and titled with that turn's prompt.

## Delegation

An agent can hand a complete task to another worktree. gtree shows a **Delegation request** card (who, where, what to
open, the exact instructions); only after you approve does a visible Claude Code / Codex / Antigravity tab open there. When it finishes,
the result is reported back to the requesting agent. The same card can be approved or rejected from the phone; handling
it on one side removes it from the other. "Always allow for this project" is set on the desktop only.

Delegation is a plugin built on gtree's primitives (open a tab, send text, wait until idle, read the result, ask the user
for approval). Drop a `plugin.toml` + script into `~/.gtree/plugins` to add another agent-callable workflow.

### Guard rules

- Look and ask are automatic; opening tabs and sending text need approval (or a per-project "always allow", revocable in
  Settings). Plugins can't bypass this.
- Delegation depth is at most 2; at most 4 delegated agents work at the same time.
- Forks only answer: file-editing and shell tools (`Edit Write MultiEdit NotebookEdit Bash`) are disabled for them.
- No recursion: forks run with `GTREE_FORK=1`, and their MCP server refuses to ask anyone else; hooks ignore their events.
- Forks run in the other session's working directory (Claude finds transcripts by cwd), with inherited Claude
  session-marker variables cleared.

## Across people

The same interaction model extends to teammates (sidebar **Teammates**), but the transport is different: gtree syncs only
metadata and messages through the team's own git repository; code stays on each person's git remote.

**Security rule**: anything a teammate sends is external input to your agent and can carry prompt injection. A message or
delegation from someone else **always** needs the recipient's own approval, enforced by gtree, with the full text and its
source shown before approving. Answers from "ask" go back to someone else, so asking can be turned off per project.

## Open questions

- Is forking a session that an interactive process is still writing to always safe?
- Which ecosystems to cover next in dependency detection (Cargo / npm / Go today).
