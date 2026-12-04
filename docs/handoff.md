# Handoff

> 中文版: [handoff.zh-CN.md](handoff.zh-CN.md)

A task is not tied to one agent. At any point another agent can take over (or help), and it knows what happened before.
After a quota limit, a network drop, a required re-login or a gtree restart, the work can always continue — **a task can
switch models at any time**.

## Goals and non-goals

What the user sees (the UI only uses these words):

1. **Continue with another agent**: tell the agent "hand this to Codex", run `gtree handoff codex`, or click the button
   in gtree — all three do the same thing: a Codex tab opens on the same worktree, already knowing where the work stands.
2. **Get a helper**: midway, an agent asks another agent to do a part (review, write tests, try another model); the
   helper's result comes back.
3. **Recover from interruptions**: quota used up, network down, signed out, gtree restarted — the tab says why it stopped
   and when it will be back. If the original agent can continue, it does; if you can't wait, hand it to another agent.
4. **Visible history**: each task has a timeline — who did which turns, the conclusions, when it broke, who took over.

Principles:

- Switching agents costs money and changes code: **it needs the user's OK by default** (like delegation), with an option
  to always allow it for a project. No silent automatic switching.
- Agents are used as they are: the new agent is the original CLI (Claude Code, Codex, …) in a real terminal. gtree does
  not wrap agents in its own chat UI.
- gtree's own "ask" uses `claude -p --fork-session`, which is billed separately from subscription usage — handoff does not
  rely on asking the original agent.
- The new agent does not get the whole conversation: the handoff brief is a bounded summary; details are pulled on demand
  through MCP.

## Tasks

A **task** is a ledger record that doesn't belong to any single agent session. It ties together:

| Field | Source |
|---|---|
| Goal + every later request from the user | Human prompts in the session (`turns.prompt`) |
| Who did each turn, and its conclusion | Stop hook + the session's last reply (`turns.summary`, `turns.session`) |
| Files changed, checkpoints | `memory::checkpoint` (`refs/gtree/agent/<session>`) |
| Plan / TODO progress | Claude's `TodoWrite`, Codex's `update_plan` (from transcripts; omitted when absent) |
| Current owner and state | Hook state (`agent_watch`) |
| Why it stopped, when it resumes | API error records (see below) |
| Handoffs and helpers | `task_events` |

Mostly this **links existing data by "one piece of work"**; what's new is the task itself, TODO extraction, interruption
detection and the handoff action.

**How sessions join tasks**:

- A new session on a worktree with no task given → a new task is created at its first **human** prompt (slash commands
  and gtree's `[auto]` notices don't count). The goal is that prompt.
- Sessions opened by a handoff or delegation start with `GTREE_TASK=<task id>` (like `GTREE_TAB`); `gtree agent-event`
  attaches them on SessionStart / UserPromptSubmit / StopFailure. Which task a session belongs to is its latest entry in
  `task_events` — no separate mapping table.
- Sessions resumed after a restart keep their task (`claude --resume` keeps the session id).
- Topic changes inside one session are not split (not reliable to detect).
- There is no reliable "done" signal yet; tasks with no activity for 90 days are pruned together with their timeline.

## One action, several entry points

All entry points call the same `handoff(task, to, mode, note)`:

| Entry | How | Goes through |
|---|---|---|
| Inside the agent | Say "hand this to Codex" / "have Codex write the tests" | MCP tool `handoff` |
| Any shell | `gtree handoff <agent> [--note "…"] [--task <id>] [--force]` | gtree open: the decision card in the app; gtree not open: **`exec` the agent in place** with the brief as its first message (no extra confirmation — you typed the command). If the original agent is still working, the command stops and explains (`--force` hands over anyway) |
| The app | Tab context menu / start page / the interruption notice | Directly |

**Modes**:

- **Takeover**: the original agent has stopped (or yields); the new agent continues **in the same worktree** — no
  collisions. If the original is still working, the user is asked to stop it first (`interrupt_tab`).
- **Assist**: the original keeps working; the helper runs **in another worktree** via delegation
  (`open_agent_tab` / `wait_tab_idle`). Its turns are recorded under the same task.

## Recognizing interruptions

Claude Code writes API errors into the transcript as structured records with `"isApiErrorMessage": true` and
`"error": "<type>"`, plus human-readable text (quota errors include the reset time). On these errors Claude Code sends the
`StopFailure` hook instead of `Stop`.

| `error` | Example text | Classified as |
|---|---|---|
| `rate_limit` | `You've hit your weekly limit · resets Nov 22 at 5am (Asia/Shanghai)` / `5-hour limit · resets 2:40pm` / `You're out of usage credits` | Quota used up (reset time parsed) |
| `rate_limit` (third-party gateway) | `API Error: Request rejected (429) · …` | Rate limited (no reset time) |
| `server_error` | `Connection lost mid-response` / `Your computer went to sleep mid-response` / `Can't reach the API server … (ENOTFOUND)` | Offline |
| `authentication_failed` / `oauth_org_not_allowed` | `OAuth access token has expired` | Needs sign-in |
| — | `403 Subscription quota is insufficient` (despite the word "quota") | Account unusable (token / provider configuration — waiting won't fix it) |
| `invalid_request` | `Prompt is too long` | Context too long (suggest `/compact` or a handoff) |
| `invalid_request` | `Request blocked … (HTTP 403) · the network … isn't allowed` | Offline (VPN / region blocked) |

Detection lives in **gtree-core** (`interrupt.rs`, pure functions tested against real samples in
`interrupt_samples/`). Per-agent format differences go through `HookAdapter::interruption(&self, payload) ->
Option<Interruption>`.

**When it's read**: never by polling. The hook already runs `gtree agent-event` on Stop / StopFailure / Notification; that
run also reads the transcript tail **from the last offset** (capped at 64 KB), recognizes interruptions and writes them
into the state. The UI takes them from `agent_watch`'s snapshot.

### Signals per agent

| | Progress | Forced stop | Early warning | Active handoff |
|---|---|---|---|---|
| Claude Code | TodoWrite | `StopFailure` | none found (only "already used up") | MCP |
| Codex | `update_plan` | samples still needed | `rate_limits` in `token_count`: `used_percent` / `window_minutes` / `resets_at` / `rate_limit_reached_type` | MCP |
| Antigravity | transcript `PLANNER_RESPONSE` | Stop with `terminationReason: ERROR` | unknown | MCP |

### Fallbacks so any agent can hand off

1. **Progress**: gtree's own per-turn records (prompt / conclusion / files / checkpoint) work for every agent; with no
   hooks at all, the terminal title (busy/idle) + `git diff`. The brief uses whatever exists.
2. **Stopped**: without a structured error, read the last few terminal lines once at the moment it stops / exits and look
   for common error text (rate limit / quota / 429 / unauthorized / can't connect). If nothing matches, say "looks
   stuck" — don't guess. Read once, never poll.
3. **Active handoff**: agents with gtree's MCP call `handoff`; others can run `gtree handoff <agent>`; the user can always
   click or say it. If the original agent still has quota, let it write the handoff note itself (most accurate).

## The decision card ("Who should continue?")

Shown under the terminal, in the Inbox, as a desktop notification and as a phone push. It contains:

- The work at hand: goal, TODO steps left, what it stopped at, number of uncommitted files.
- Candidates: every installed agent with its availability (signed in, % of usage used if known). The original agent's
  row depends on the reason: "Wait until it's back at 17:00", "Sign in again in its terminal", "Wait for the network" —
  choosing it is the same as Esc.
- A recommended choice: available, with quota left; after you pick one for a project, that choice is recommended next
  time. ↩ confirms, number keys choose, Esc closes. "Don't ask again for this project — hand to X (you'll still be
  notified)" is stored in the `handoff.auto` preference (project root → agent), separate from delegation's "always allow".
- When an agent asks to hand off, or you say "hand this to X", the named agent is recommended — and **you can change it**
  on the card.

Candidate availability: Claude's sign-in is checked from `oauthAccount` in `~/.claude.json`, `.credentials.json` or
`ANTHROPIC_API_KEY` (the keychain is not touched); Codex runs `codex login status` (3 s timeout). Both are cached for 60 s
and read in the background only while the card is open.

**Handing back**: when the original agent's quota reset time arrives, gtree offers "X is back · Hand it back?" (the
current agent must be idle).

## The handoff brief

The new agent's first message. **Bounded (≤ 6 KB)**, assembled by a pure function in gtree-core from ledger data (no model
call, no cost, milliseconds). It opens with one plain sentence about who was doing the work and why it is being handed
over, then:

```
Goal: <first human prompt, truncated>
Later requests: <later human prompts, one line each, at most N>
Progress: <conclusions of recent turns, truncated; older ones only counted>
TODO: <progress>
Workspace: uncommitted changes <git diff --stat>; latest checkpoint <hash>
Last doing: <last turn's conclusion / last reply before the interruption>
More detail: call gtree's MCP tool task(id=<id>) for the full timeline; history / recall work as usual.
<note from the user or the previous agent>
```

Written in Chinese or English depending on the UI language (`gtree_net::tr`). "Last doing" is omitted when it equals the
last turn's conclusion. The diff itself is not included — the new agent runs `git diff` if it needs it.

## Helpers attached to the task

- When the requesting session belongs to a task, MCP `open_agent_tab` (and `gtree call open_agent_tab` from plugins)
  carries the `task`. After the user approves and the tab opens, a **`delegate`** event is recorded (agent = helper,
  session = requester, detail = "helper's worktree: what it was asked", truncated to 300 bytes).
- The helper tab gets `GTREE_TASK=<id>` **and `GTREE_TASK_ROLE=assist`**. Its SessionStart records an **`assist`** event and
  does **not** change the task's owner; its prompts and forced stops don't change the owner or state either (the original
  agent is still working). Whether a session is a helper is looked up from the timeline (`is_helper`), not from the
  environment — a helper resumed after a restart (`--resume` without `GTREE_TASK`) is still recognized.
- In the `task` tool and the brief, helper turns are labelled with the helper agent and its worktree; the helper's
  instructions do not count as the user's "later requests".
- If the requester isn't part of any task (no hooks, unknown session id), nothing is attached.

## Continuing after interruptions

| Interruption | When the original agent can continue | When you can't wait |
|---|---|---|
| gtree restart | Sessions are restored in place; see below | — |
| Network down | Claude Code retries by itself | Hand to another agent |
| Quota used up | Claude Code itself queues "Continue the task…" when quota resets | Hand to another agent; hand back later |
| Needs sign-in | The tab says to `/login` in that terminal | Hand to another agent |
| Context too long | Suggest `/compact` | Hand off (the brief is already compressed context) |
| Agent process gone / stuck | Resume the session from history | Hand the task (timeline + checkpoints) to any agent |

**After a restart** (`~/.gtree/sessions.json`, written every 2 s while running; records carry `busy` and `interrupted`):

- Sessions that were **working or waiting for approval** are resumed and told to continue automatically.
- Sessions that had been **forced to stop** are resumed but not prompted — sending "continue" while quota or network is
  still out is pointless. A bar under the terminal asks "This was in the middle of something before the restart. Carry
  on?"; only clicking **Continue** sends the message (through `say_to_tab`). The offer clears once you type into that tab
  yourself or dismiss it; until then it survives further restarts.
- Both behaviours follow the existing session-restore setting; turning it off only reconnects the tabs.
- Agents whose terminal title doesn't show state (Antigravity, Codex) are recorded as idle when no hook state exists, and
  are not prompted.

## Where the code lives

```
gtree-core   interrupt.rs   error records → Interruption{kind, resets_at, at} (pure + sample tests)
             task.rs        Task / TaskEvent types; brief() builds the bounded handoff brief
             hook_adapter   per-agent interruption() / TODO formats
gtree-net    ledger         tasks, task_events; turns.task; tasks_rev trigger gives an O(1) signature
             handoff.rs     orchestration: resolve task → approval → open tab (GTREE_TASK) → record events
             mcp            tools handoff, task; open_agent_tab carries the task
             agent-event    on Stop / StopFailure / Notification: read the tail, attach to task, record events
gtree-ui     state/task     task snapshot published with agent_watch's existing tick (no extra polling)
             views          interruption marks on tabs, the decision card
             main.rs        subcommands `gtree handoff`, `gtree task`
             AgentProvider  first-message spawn; env GTREE_TASK; availability() for the card
```

## Performance rules

Almost everything here is extra bookkeeping on events that already happen:

1. **Zero idle cost**: no new polling. Interruption detection rides on the hook process that runs anyway; the UI's task
   snapshot ticks with `agent_watch` and skips the database if the signature hasn't changed. The only timer exists
   **only** while a task waits for a reset, set to the earliest reset time.
2. **Incremental reads only**: transcripts are read from the last offset, with a capped tail; TODO extraction is part of
   the existing incremental session index.
3. **No IO on the main thread**: ledger access, `git diff --stat` and building the brief run in the background.
4. **Bounded memory**: only a one-line summary per open task stays resident; timelines are read in pages when opened; the
   brief is built on demand.
5. **Bounded disk**: `task_events` are pruned with `Ledger::prune_old` (finished tasks after 90 days).
6. **Measured**: idle CPU and memory with and without this feature within 1%; extra time in the hook's `agent-event`
   < 5 ms; opening a 10,000-event timeline < 50 ms.

## Not done yet / open

- A task timeline UI (the current per-turn list needs a rethink first).
- More agents as handoff targets (Gemini CLI, Copilot, OpenCode — via ACP or hooks).
- Codex's quota / network error format in its transcripts (samples needed); Antigravity's forced-stop details.
- An early "almost out of quota" warning for Claude — no signal found on disk yet. Codex's `rate_limits.used_percent`
  could drive one.
