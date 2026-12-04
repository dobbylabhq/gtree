# Architecture

> 中文版: [architecture.zh-CN.md](architecture.zh-CN.md)

How gtree is layered and how data flows. UI behavior is in [ui.md](ui.md); build and run instructions are in [development.md](development.md).

## Repository layout

```
gtree/
├── docs/                     ← documentation
├── integrations/claude-code/ ← Claude Code integration (hooks + prompt + install notes)
├── Cargo.toml                ← workspace root
└── crates/
    ├── gtree-core/           ← pure Git logic; no UI, no AI dependency
    │   └── src/
    │       ├── repo.rs       ← Repository handle (open / validate)
    │       ├── worktree.rs   ← worktree enumeration, ahead/behind, uncommitted counts
    │       ├── branch.rs     ← branch list (by tip time, local first)
    │       ├── graph.rs      ← commit DAG + lane layout
    │       ├── diff.rs       ← tree-to-tree diff across revs (imara line hunks); uncommitted split into staged / unstaged
    │       ├── hunk.rs       ← stage / unstage / revert one hunk: single-hunk patch + `git apply`
    │       ├── git_ops.rs    ← write operations by shelling out to system git
    │       ├── fs_filter.rs  ← routes file-watch events to worktrees and applies .gitignore
    │       ├── snapshot.rs   ← legacy working-tree snapshots
    │       ├── agent.rs      ← agent session state (hook event → phase / detail)
    │       ├── hook_adapter.rs ← per-agent hook contracts (valid pass-through responses)
    │       ├── interrupt.rs  ← recognizes "forced stop" (quota, rate limit, offline, …)
    │       ├── transcript.rs ← transcript (jsonl) blocks → conversation entries → terminal text
    │       ├── claude_sessions.rs ← session history index (Claude Code / Codex / Antigravity), attributed to repos by cwd
    │       ├── convo.rs      ← transcript → chat events for the phone conversation view
    │       ├── cc_prompt.rs  ← parses Claude Code permission prompts from the screen
    │       ├── task.rs / quota.rs ← handoff tasks and agent availability
    │       ├── mr.rs         ← MR / PR status via glab / gh
    │       ├── filetree.rs   ← worktree file tree (git view: tracked / untracked / ignored)
    │       ├── fs_ops.rs     ← file-tree writes: create, rename / move, delete, name checks
    │       ├── overlap.rs    ← cross-worktree file overlap detection
    │       ├── search.rs     ← cross-file content search (`git grep`)
    │       └── symbols.rs    ← go-to-definition symbol index (tree-sitter, by name, no LSP)
    ├── gtree-ai/             ← optional AI layer (diff annotation / summaries; not wired in yet)
    ├── gtree-net/            ← cross-project agent collaboration (see agent-network.md)
    │   └── src/
    │       ├── ledger.rs     ← cross-project ledger: ~/.gtree/gtree.db (SQLite, WAL, multi-process)
    │       ├── deps.rs       ← project dependency detection (Cargo / npm / go.mod)
    │       ├── look.rs       ← "look": all agents and worktrees across projects; session-start context
    │       ├── ask.rs        ← "ask": a fork of the other session answers (claude -p --resume --fork-session)
    │       ├── guard.rs      ← edit-collision warnings and agent-to-agent messages
    │       ├── handoff.rs / memory.rs ← handoff, turns, checkpoints
    │       ├── gui_rpc.rs / orchestrate.rs / plugins.rs ← delegation and agent plugins
    │       ├── team.rs / team_crypto.rs ← teammates' live changes over git refs, signed / encrypted
    │       ├── sim_*.rs      ← simulator MCP tools
    │       └── mcp.rs        ← `gtree mcp`: MCP server for agents (stdio JSON-RPC)
    ├── gtree-sim/            ← built-in iOS Simulator (no git / gpui dependency)
    │   └── src/  simctl.rs, registry.rs, build.rs, display.rs (IOSurface), hid.rs (touch / keys),
    │             ax*.rs (accessibility tree), models.rs, download.rs, applog.rs, crash.rs, appdata.rs, objc.rs
    ├── gtree-remote/         ← phone remote-control server: HTTP / WS, E2E channel, devices, push, relay tunnel, mDNS
    ├── gtree-dnssd/          ← minimal Bonjour (dns_sd) FFI shared by desktop and the phone app
    ├── gpui-term/            ← standalone embeddable GPUI terminal (MIT OR Apache-2.0; see its README)
    └── gtree-ui/             ← GPUI application
        └── src/
            ├── main.rs       ← entry + subcommands (snapshot / agent-event / install-claude / mcp / session-context /
            │                    edit-guard / checkpoint / handoff / call / team-sync / …)
            ├── app.rs        ← window creation, global key bindings, launch flags (--tab / --select / --snapshot)
            ├── claude_integration.rs, codex_integration.rs, antigravity_integration.rs ← integrations for the three agents
            ├── agent_providers/ ← per-agent knowledge (claude.rs / codex.rs / antigravity.rs: commands, session logs, resume, availability)
            ├── hook_kit.rs   ← generates hook scripts / commands installed into other agents (fail-open)
            ├── open_request.rs ← `gtree <path>`, single-instance socket, cold-start launch
            ├── cli_install.rs ← installs the `gtree` command into PATH
            ├── updater.rs    ← release auto-update
            ├── prefs.rs      ← preferences in ~/.gtree/settings.json
            ├── capture.rs    ← captures gtree's own window (no screen-recording permission)
            ├── remote.rs, remote/ ← glue between the UI and gtree-remote
            ├── plugins/      ← UI feature plugins (Markdown preview, PDF preview)
            ├── i18n/         ← UI strings (en / ja / zh), one file per area
            ├── state/        ← Entity layer: workspace.rs, history.rs, network.rs, file_buffer.rs, file_ops.rs
            └── views/        ← View layer, roughly one file per view (root, chrome, sidebar, overview, graph_view,
                                 diff_view, file, file_tab, panes, ai_terminal, chat, network, settings/, onboarding, …)
```

Most views are `impl RootView` blocks spread across files in the same crate, sharing `RootView`'s `pub(crate)` fields. This avoids splitting state into many Entities and lets you edit a view without scrolling through thousands of lines. `views/chat.rs` is the exception: it takes a `ChatRender` parameter struct and does not touch `RootView` internals — new views should follow that pattern.

## Layering (the most important rule)

```
gtree-core        ← knows git only; no UI, no AI
    ↓ returns plain Rust types (no serialization)
gtree-ai          ← knows AI APIs only; consumes gtree-core metadata structs (not wired into the UI yet)
gtree-net         ← cross-project: ledger, deps, look / ask, MCP. Depends on gtree-core and gtree-sim
gtree-sim         ← iOS Simulator only (Xcode private frameworks + simctl)
gtree-remote      ← HTTP / WS / protocol for the phone; knows nothing about GPUI (UI implements `Host`)
gtree-ui (state/) ← owns core / net / sim / remote output, drives the UI
    ↓ cx.notify()
gtree-ui (views/) ← renders only; no business logic
```

**Strict rule**: code in `views/` never calls gitoxide directly; it goes through an Entity in `state/`.

## GPUI Entity model

```
user action (View) ── cx.update(&entity, |state, cx| ...) ──▶ Entity (business logic)
                                                                 │ cx.notify()
                                               View re-renders ◀─┘ (pure function of state)
```

No channels, no `Arc<Mutex>`, no message queues. Updates are synchronous; GPUI schedules rendering. Heavy git work runs in `cx.background_executor().spawn(...)` and writes back with `entity.update()`.

### Cached sections and the spinner overlay (views/section.rs, views/tick.rs)

GPUI rebuilds the element tree from the root every frame, and the root view is never cached. A frame is triggered by any view's `notify` (marks ancestors dirty) and by `notify` from **any Entity read during the previous frame**. Since most UI is `impl RootView`, gtree keeps the per-frame rebuild small:

```
RootView (thin shell: toolbar, status bar, overlays; rebuilt every frame)
 ├─ Section::Sidebar ─┐ cached views: reuse last frame's layout and paint unless dirty;
 ├─ Section::Main     │   they observe RootView, so a RootView notify rebuilds them
 │    └─ TerminalView ┤   (also cached; terminal output repaints only itself)
 ├─ Section::Files   ─┘
 └─ SpinOverlay        paints all spinners / bells every 80ms; dirties only itself and RootView
```

- A cached view is **not** invalidated when a non-view Entity it read changes. When a section starts reading a new non-view Entity (`WorkspaceState`, `HistoryState`, `NetworkState`, `FileBuffer`, terminals), make that Entity's changes notify RootView. Global state (settings, update card, remote) changes call `refresh_windows()`, which bypasses caches.
- Terminals: what the outer UI needs (title-derived state, topic, exit, phone activity) is cached in `TabGuard.outer` (`OuterState`); rendering reads only that, so hidden tabs producing output don't trigger frames. For agents whose terminal title doesn't report the session (`AgentProvider::title_reports_session` false: Codex, Antigravity), the tab name is cached in `TabGuard.alt_name`, computed by `refresh_tab_names` in each `agent_watch` round (last prompt from hooks, else resumed session title). Such tabs with no known state count as open and idle (`ai_terminal::tab_phase`).
- Spinners: `tick::anim_icon` inside a section only registers position / clip / color at paint time; `SpinOverlay` draws them on an 80ms tick (12.5fps). Things that float over scrolled content (sticky sidebar headers) are marked with `tick::occluder`. Do not use `with_animation` or `request_animation_frame` for persistent animations — they redraw the whole window every frame.
- Session restore (`views/session_restore.rs`): agent tabs whose session id was never reported by a hook are saved as `agent` + empty session + start time + Enter timestamps (`Terminal::submit_times`). On launch they are matched against the agent's own prompt log (`AgentProvider::prompt_log`) by time (`match_sessions`); ambiguous matches are dropped rather than guessed. Unmatched tabs reopen as a shell with a "resume the latest conversation?" hint that runs `continue_command` (e.g. `agy --continue`, `codex resume --last`).

## Key data structures (cross-layer contract)

Defined in `gtree-core`, shared by `gtree-ui` / `gtree-ai`, passed as Rust types (not serialized).

```rust
// graph.rs
pub struct CommitNode { oid, parents, message, author, timestamp, refs, diff_stat, lane }
pub struct GraphRow  { node_lane, node_color, edges: Vec<GraphEdge>, lane_count } // per-row edges, fits virtual scrolling
pub struct GraphEdge { from_lane, to_lane, from_y, to_y, color }

// diff.rs
pub struct FileDiff { path, status: ChangeStatus, insertions, deletions, hunks: Vec<DiffHunk>, binary, old_text, side: Option<DiffSide> }
pub enum DiffSide { Staged, Unstaged, Conflicted } // uncommitted only; a partially staged file has one of each, keyed by FileDiff::key()
pub struct DiffResult { files, left_oid, right_oid, truncated }

// worktree.rs
pub struct WorktreeInfo { name, path, branch, head, is_main, is_locked, is_dirty, change_count, ahead, behind }
```

`WorktreeInfo.head` is a 7-char short oid; compare with a full oid via `full.starts_with(&short)`.

## Commit graph

- `graph::load_graph_filtered(repo, limit, branch)` starts a `rev_walk` from **all branch tips + HEAD** (or one branch) and takes `limit` commits by commit time. Because old branches' tips can fall outside `limit`, the `must_include` parameter keeps walking until the target oid is reached (with a cap), so the current HEAD's branch never disappears.
- `graph::layout(nodes)`: classic `git log --graph` lane assignment producing self-contained per-row edge segments (top half + bottom half), suitable for `uniform_list`. The UI draws Bézier edges per row with a GPU canvas + `PathBuilder`.

## Auto-fetch and local watching (state/workspace.rs)

- **Auto-fetch**: the active workspace runs `git fetch --all --prune` immediately and every 180s; new refs silently refresh branches and ahead/behind.
- **Teammates' live changes** (`gtree-net/src/team.rs`, `load_team`, background): if the repo has `gtree.shareLive` set (repo git config), `publish_all` builds a tree from each worktree's in-progress changes (uncommitted + committed-but-unpushed) using a temporary index, `commit-tree -p HEAD`, and force-pushes it to `refs/gtree/live/<email>/<branch>` (`--no-verify`; not a branch, no CI). Multi-person repos also `fetch --prune +refs/gtree/live/*:refs/gtree/team/*`. Pushes are also triggered 10s after local changes settle (`team_dirty_at`), and a 30s teammate loop runs for foreground multi-person repos (`start_team_loop`). `gtree team-sync <repo>` pushes + pulls once for manual testing.
- **Teammate identity, signing, encryption** (`gtree-net/src/team_crypto.rs`). Anyone with push access can push a ref claiming to be someone, so content is signed:
  - One key per git email (`~/.gtree/team-keys/<email>.key`, 0600; seed → ed25519 signing + x25519 receiving keys). Public keys are self-signed and pushed to `refs/gtree/keys/<who>`, fetched into `refs/gtree/peerkeys/*`.
  - Trust on first use (`~/.gtree/team-keys/known.json`); if an identity changes, its snapshots and messages are refused until the user confirms.
  - Snapshot commit messages carry `Gtree-Time` / `Gtree-Sig` (who / branch / tree / parent / time); unverifiable ones are hidden and excluded from collision checks.
  - Messages: ephemeral x25519 → ChaCha20-Poly1305, sender-signed; receiver verifies signature, recipient, id, time window (≤7 days old, ≤1h in the future), replay, and a cap of 20 pending per teammate. Failures are deleted remotely and recorded as rejected.
  - All teammate-supplied text goes through `clean()` (control chars, ESC, bidi, zero-width, Unicode tag chars, variation selectors) and `defang` before reaching an agent.
  - Anti-flooding: unknown senders' messages are rejected; per person only the first 20 messages / 10 branches are verified; objects over 64KB are not read.
  - If the trust store can't be read (`Trust::Unavailable`), everything stops and nothing is deleted.
  - Known limitation (inherent to TOFU): someone can register another person's email before that person enables the feature.
- **Local change watching** (two signals, one 1.5s poll loop):
  - **`.git` signature**: mtimes of key `.git` files (index / HEAD / refs / logs …). Change → full silent reload (worktrees, branches, graph, statuses) and drop the ignore-rule cache.
  - **Working-tree paths**: `notify` (FSEvents / inotify) recursively watches the project root plus linked worktrees outside it (`sync_fs_watch`). The callback only accumulates paths in `fs_events` (`.git` / `target` / `node_modules` dropped immediately; >20k in a batch = overflow → light refresh of every worktree). The poll loop runs each batch through `gtree_core::fs_filter` in the background: ① longest-prefix match to a worktree (`.claude/worktrees/agent-*` map to themselves); ② that worktree's ignore rules (gix excludes, cached per worktree, rebuilt when `.gitignore` changes; tracked files always count). Only affected worktrees get a **light refresh** (`refresh_worktrees`): status + line counts, current worktree's status and file tree, overlaps via `OverlapCache`. Worktree list, branches and graph are untouched. New data that depends on working-tree contents must hook into the light refresh, not force a full reload.
- **Reload is split fast / slow**: `reload_inner` computes graph / branches / worktrees / status (in-process gix, cheap) and writes back immediately; `reload_merge_state` runs `detect_overlaps` + `merged_refs` (per-branch `git merge-tree`, can take seconds) as a separate background task. `merged_refs` is cached by `refs_signature` (mtimes of refs/heads, refs/remotes, packed-refs). For a single branch use `is_merged()`, never `merged_refs()`.

## Branch MRs (core/mr.rs + state/workspace.rs)

- MR / PR status, number, link and title come from the user's **`glab` (GitLab, incl. self-hosted) / `gh` (GitHub)**, inheriting their login; gtree stores no tokens. Platform is chosen from the origin host (github → gh, bitbucket → skip, otherwise GitLab).
- Commands run in the user's **login shell** (`$SHELL -lic`), because a Finder-launched app lacks the user's PATH and tokens. All branches are queried in one shell script separated by `@@GTREE_MR@@ <index>` lines; 30s timeout.
- Only the latest MR per branch. Missing tool / not logged in / network errors return empty silently, and an empty result does not clear previous results.
- Queried at startup, when a worktree's branch set changes, and after each auto-fetch (`Workspace::reload_mrs`, non-reentrant). Stored in `Workspace.mrs`.
- Used in the sidebar and start page; both treat **the MR as authoritative for "merged"** (squash merges aren't recognized by git). The UI also writes `mr-merged-branches` so hooks use the same definition.

## Agent status (core/agent.rs + state/workspace.rs)

The pipeline is one-way and connectionless, shared by Claude Code, Codex and Antigravity:

```
agent hook ──stdin JSON──▶ `gtree agent-event` (one-shot process, ~8ms)
                                   │ atomic write (tmp + rename)
                                   ▼
            <common_dir>/gtree/agent-<worktree>--<session>.json  (one per session)
                                   │ RootView's agent_watch scans all projects every 2s in the background
                                   │ (directory mtime signature; skip parsing if unchanged and parsed within 10s)
                                   ▼
     one snapshot ──┬─▶ RootView.agent_watch (per-worktree: notifications, pending badge, collaboration view)
                    ├─▶ WorkspaceState::set_agent_sessions ──▶ cards, sidebar, ⌘Y
                    └─▶ agent_watch::sessions_snapshot ──▶ phone server
```

Why files instead of a local HTTP port: no new dependency, no port, no token, no interface that any local process can hit; events persist when the UI is closed; files disappear with `.git` when a worktree is removed. Latency ≤2s is fine. **`agent_watch` is the only reader** of these files — new code should read its snapshot, never call `load_sessions` itself (and never in `render`).

- `core/agent.rs` maps hook payloads to `(AgentPhase, detail)` (pure, tested) and does atomic reads / writes. The `agent` field identifies Claude / Codex / Antigravity; per-agent payload differences are handled by `hook_adapter`.
- Hook `cwd` follows `cd` inside the session; locate the repo with `gix::discover`, not `gix::open`.
- `agent_watch` has its own mtime signature (`agent::signature`) instead of piggybacking on `.git` changes: a thinking or waiting agent touches no files, but "stuck" must show immediately.
- Staleness: `Working` / `Tool` older than `STALE_SECS` (10 min) display as `Idle`.
- **Stored per session, summarized per worktree**: `load_all` / `load_for` pick a representative (waiting / error > running > idle, newest first). Use `load_sessions` / `sessions_for` for all sessions. Orphans are cleaned on read (`is_orphan`): directory gone, owning gtree gone, or recorded `pid` gone (checked against the executable path to avoid pid reuse); without a pid, one day with no events (`ORPHAN_SECS`).
- **Closing a tab clears it**: terminals are started with `GTREE_TAB=<gtree pid>-<n>`; hooks inherit it and `agent-event` records it as `tab`. When a `TabGuard` drops, `forget_tab` deletes its state, again after 3s (a final hook may write it back). If gtree crashed, a dead pid in the tab marker marks it orphaned.
- **pid + host**: on SessionStart (or first UserPromptSubmit) `agent-event` walks `ps` up from itself: first agent ancestor (claude / codex / agy) = `pid`, first gtree / `.app` above it = `host` (shown as e.g. "1 AI open in iTerm").
- Mapping a session to a tab: always by the tab marker, never by worktree guessing. Tab icons and jump targets use `ai_terminal::combine_phase(hook_phase_of_tab(..), title)`; the terminal title shows idle / working but not "waiting for approval".
- Subagent events (`isolation: worktree`) carry the parent's session id and their temporary worktree vanishes; `agent::load_all` deletes state files whose directory no longer exists.
- **Forced stops** (`core/interrupt.rs`): on an API error Claude Code sends `StopFailure` instead of `Stop` (payload: `error` type, optional `error_details`, `last_assistant_message`). `HookAdapter::interruption(payload)` yields `Interruption { kind, message, resets_at, at }`, kind ∈ quota exhausted / rate limited / offline / login expired / account unusable / context too long / other. Antigravity maps `terminationReason: ERROR`; Codex has no equivalent. If the hook lacks the message or reset time, `apply_event` reads the last ≤64KB of the transcript for the latest `isApiErrorMessage` record. Reset times like "resets 5am (Asia/Shanghai)" are resolved with jiff. Stored in `AgentState.interruption`, `phase = Error`, cleared only by the next UserPromptSubmit. Two counter-intuitive classifications: `403 Subscription quota is insufficient` is a token / provider config problem ("account unusable"), and a `Request blocked … (HTTP 403)` network message is "offline". Samples live in `interrupt_samples/`.

## Embedded terminal (crates/gpui-term + views/ai_terminal.rs)

The AI tab runs the real agent CLI (`claude` / `codex` / `agy`) in an embedded terminal rather than re-implementing its UI (plan mode, prompts, `/` commands, MCP management…), so new agent features work for free.

`gpui-term` is a **standalone crate** (MIT OR Apache-2.0, depends only on `gpui` and `alacritty_terminal`):

| Layer | Owner |
|---|---|
| Terminal protocol, grid, scrollback, PTY | `alacritty_terminal` |
| PTY events into GPUI, answering terminal queries, input / paste / selection / size | `gpui-term/terminal.rs` |
| Drawing (merged backgrounds, fixed cell width text, wide chars, cursor, IME) | `gpui-term/element.rs` |
| Keyboard, mouse, clipboard | `gpui-term/view.rs`, `keys.rs` (pure, tested) |
| Freezing old scrollback of hidden terminals into a compact form | `gpui-term/frozen.rs` (pure, tested) |
| Who owns the terminal size: desktop or phone | `gpui-term/size_owner.rs` (state machine, tested) → `Terminal::{remote_resize, remote_release, desktop_claim}`; see [mobile.md](mobile.md) |
| One terminal per worktree, spawn, theme colors | gtree's `views/ai_terminal.rs` |

- **Scrollback memory**: alacritty uses 24 bytes per cell, whole-width rows (100 cols × 10k lines ≈ 24MB). A terminal not laid out for 60s has scrollback older than the newest 1000 lines packed into `Frozen` (≈1/7–1/10 size) on a 30s timer, and restored before layout, resize, scrolling, search, selection, or the first timeline sync. Freezing shifts "scrollback + screen" indices (`Frozen::head`, `Timeline::sync_head` follow it). New `&mut self` methods that read history must `thaw()` first; `Terminal::text()` excludes frozen lines. Never freeze in the alternate screen.
- Programs **query** colors (OSC 11) and size / cursor; replies to `PtyWrite` / `ColorRequest` / `TextAreaSizeRequest` must be written back, or Claude Code guesses the wrong theme. A `min_contrast` of 3:1 keeps hard-coded colors readable.
- `alacritty_terminal` doesn't set `TERM`, and Finder-launched apps have no `LANG`; gtree sets both.
- Agents are started via `$SHELL -lic '<agent command>; exec $SHELL -l'` (interactive + login so PATH is complete); each provider's `AgentProvider::spawn_command` builds the command.
- When gtree is launched from inside a Claude Code session, `main.rs` clears the inherited session markers and `ANTHROPIC_*` variables (`forget_parent_claude_session`), otherwise child sessions stop saving transcripts or use stale credentials.
- Resizes are debounced (`resize_settled`: first one immediately, then the last after 150ms idle); dragging a split divider uses `hold_resize`.
- Closing a terminal: record process tree → SIGTERM → SIGKILL after 3s → only then close the PTY (closing the PTY first deadlocks shell and agent).
- Key context is `"Terminal"`; gtree's `ctrl-p` / `ctrl-f` and gpui-component's `tab` are bound to `NoAction` there.
- Typing into a terminal on the user's behalf always goes through `RootView::say_to_tab` (`views/say.rs`); see "Phone conversation view".

## Agent session history (core/claude_sessions.rs, state/history.rs)

Answers "which agent sessions did this repo have". Sources:

- Claude Code: `~/.claude/projects/<encoded start dir>/<sessionId>.jsonl` (`$CLAUDE_CONFIG_DIR` first).
- Codex: `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*.jsonl` (default `~/.codex`); session names from `session_index.jsonl`.
- Antigravity: `~/.gemini/{antigravity-cli,antigravity,antigravity-ide}/brain/<conv-id>/.system_generated/logs/transcript.jsonl`; prompts in `history.jsonl` in the same directory.

All read-only; gtree never writes to these directories.

- **Attributed by each record's `cwd`**, not by folder name (the folder is the start directory, and its name can't be decoded back to a path). All folders are scanned; `sessions_under(roots)` filters by path components. Each file remembers which agent it belongs to (`Agent`); summaries and search hits carry it.
- **Incremental**: each file stores a parsed byte offset (always after a newline); a trailing half line waits for the next read. A shorter file means rewritten → reparse.
- **Lazy fields**: `message` / `attachment` stay `RawValue` until a record could be a human prompt.
- **Disk cache** (`with_cache`, `~/.gtree/session-index.json`, 0600): per-file (offset, aggregate) pairs, so a stale cache only means more incremental reading. Bump `CACHE_VERSION` whenever `ingest*` output changes. `refresh` never writes; `state/history.rs` saves in the background (at most every 60s; temp file + rename). Claude-only indexes (`ask::target_of`, `gtree claude-sessions`) read the cache but never write it.
- **One index per UI process** (`shared_index()`, `OnceLock`) shared by ⌘Y history and the collaboration view.
- **"Human prompt" detection** (Claude Code): most `type=user` records are tool results; `<…>`-prefixed text is system wrapping; messages typed while the agent works are `queued_command` attachments (excluding `origin.kind = task-notification`). Only `<folder>/<id>.jsonl` is read; `<id>/subagents/*.jsonl` belongs to the parent.
- **Replay = display-only terminal**: `load_transcript` recognizes the agent's format from the file and rebuilds entries (`core/transcript.rs` merges blocks and backfills tool results; unanswered tool calls are `Interrupted`), `transcript::to_ansi` lays them out like Claude Code (`❯`, `⏺`, `⎿`, colored diffs), and `gpui_term::Terminal::display` shows it. `claude --resume` can't be used because it only draws a recap + last turn.
- **Search**: prompt and reply text (no tool output / thinking) with jsonl line numbers stays in memory. Queries are in-memory substring matches: multi-word AND, ASCII-case-insensitive via a regex literal (`CiTerm`) so byte offsets map back to the original; CJK needs no tokenizer. Results are grouped per session in `state/history.rs`. Opening a result runs `Terminal::find` in the replay and jumps to the first hit.
- Stale results (from a previous repo or selection) are discarded.
- CLI: `gtree claude-sessions [--search <q>]` (JSON). Agents look up past work through the MCP tools `history` / `recall`, which read ledger turns (see "Timeline").

## Files and editing (core/filetree.rs, views/panes.rs, views/file*.rs)

### Main-area split panes (`views/panes.rs`)

The main area of a worktree is a binary tree (`PaneLayout`, `views/panes/layout.rs`, pure data, tested): leaves are panes with a tab row `Group { tabs: Vec<PaneTab>, active }`, where `PaneTab` = `Term(marker)` or `Doc(DocItem)` (file / uncommitted changes / one agent turn); inner nodes are `Row` / `Col` splits with a ratio. At most `MAX_PANES` (4). Stored per worktree in `RootView::main_layouts`.

- **Terminals are owned by `WtTerminals`; panes only hold ids.** `sync_panes` reconciles every frame and keeps `WtTerminals.active` and the focused pane in sync both ways (`synced_term` remembers last frame's match). To switch to a terminal use `reveal_term`.
- **File tabs**: each has view state `FileTab` (`views/file_tab.rs`, keyed by `(worktree, pane id, rel path)` in `RootView::file_tabs`: its own `EditorState`, preview toggle, image zoom, PDF page, pending selection). Content is a shared `FileBuffer` Entity (`state/file_buffer.rs`, keyed by `(worktree, rel path)`): `base`, `text`, `version`, `edit_gen` + `last_editor`, `edited`, `note`. One `EditorState` can only be drawn in one place, so the same file in two panes / windows = one buffer, many editors; other editors pull edits via `diff_span` + `replace` (cursor, scroll and undo survive); only a disk reload (`version`) triggers `set_value`.
- "Uncommitted changes" and "turn detail" appear at most once per layout (`PaneTab::unique`). Moving a tab moves its state (`move_file_tab`); `gc_file_tabs` drops state for tabs no longer in the layout.
- **Where things open** (`PaneLayout::open_doc`): existing tab in the focused pane → focused pane if it shows a doc → last-used doc pane (`doc_pane`) → split right. "Current file" (`current_doc` / `current_file_key`) drives ⌘S, ⌘F, ⌘G, go-to-definition, history and navigation.
- **Unsaved changes**: closing tabs / panes goes through `change_layout_guarded`, which simulates on a copy to find edited buffers that would lose their last view (`unsaved_lost`); "Save" writes synchronously before closing.
- **Drag and drop**: payloads `PaneTabDrag` / `FileRowDrag`. `on_drag_move` is delivered to every element listening for that type, so check `ev.bounds.contains(position)` first; update `drop_hint` only on change and clear it in render when no drag is active.
- **Persistence**: `~/.gtree/layouts.json` key `main_layouts` (`{ worktree path: PaneLayout }`), written on change, not by `--snapshot` instances. `PaneLayout::restored` drops terminal tabs and missing worktrees, keeps at most 50.
- **Open in new window** (`views/file_window.rs`): its own `EditorState` over the same `FileBuffer`; reloads on activation unless edited. ⌘W is handled by the window itself (`track_focus` + `CloseActive`), with a global `CloseActive` fallback in app.rs (`is_file_window`).

### Editing and saving

The editor is gpui-component's code editor (`EditorState` + `Editor`: line numbers, tree-sitter highlighting, folding, search). Saving uses `filetree::write_text_if_unchanged`: if the file on disk is no longer `base` (an agent changed it), gtree does not write and lets the user choose — agents edit the same files constantly. Writes are in place (no rename) to keep the executable bit. `set_value` does not emit `InputEvent::Change`; only typing / `insert` / `replace` do. Code does not wrap by default, Markdown does (⌥Z toggles per tab). Horizontal scroll width is computed by display width via a patch in `vendor/gpui-base`; `file_tab::follow_caret_x` handles horizontal follow after distant jumps.

### File tree

- **Listing comes from git, not a filesystem walk**: `git ls-files` (tracked) + `--others` (untracked, per file) + `--others --ignored --directory` (ignored; whole ignored dirs as one line). Ignored dirs (`target`, `node_modules`) are **lazy**, read one level on expand (`filetree::list_dir` + `splice`). Tracked files deleted in the working tree are dropped using status `D`. `.DS_Store` / `Thumbs.db` hidden.
- **Flat array + depth**, not a nested structure (equal-height rows for `uniform_list`; folding is just filtering). Sorting is per path segment, directories first.
- **Status roll-up**: directories show the most notable descendant status (conflict > modified > staged > untracked) and overlap markers.
- Only the top level is expanded initially; user expand / collapse state is preserved across refreshes.
- **Writes** (create / rename / move / delete): disk work in `core::fs_ops` (paths relative to worktree root, validated by `safe_rel`: no absolute paths, `..` or empty segments; no overwrites). Delete moves to Trash via `trash.rs` (`NSFileManager trashItemAtURL`, no extra permission), falling back to permanent delete after confirmation. `WorkspaceState::fs_op` runs in the background then `reload_status`; renames update tab paths (`PaneLayout::rename_files`), `file_tabs` / `file_buffers` keys, `FileBuffer::renamed`, highlighting, and file windows.
- **Plain folders** (not a git repo): `WorkspaceState.is_git` is recomputed each refresh; the worktree list is `worktree::plain_folder(root)` and the tree uses `filetree::scan_plain`. Git-only machinery (ledger, git signature, auto-fetch, teammates) starts in `start_git`, also after `git init`.

### Git gutter and hunk staging

- **Editor gutter** (`views/git_gutter.rs`): `FileBuffer` keeps the HEAD content (`diff::head_text`) and `line_hunks` against it, recomputed 300ms after edits in the background. Markers are drawn by a canvas placed **after** the `Editor` (so it measures this frame's layout) using `range_to_bounds`, clipped with `with_content_mask`. Don't use text decorations — they merge with syntax highlighting and break it. "Revert this hunk" uses `diff::revert_hunk` (undoable).
- **Hunk staging** (`gtree_core::hunk`, `views/diff_view.rs`): `diff::compute_worktree_diff` lists files with `git status --porcelain=v2 -z --no-renames -uall`, producing a staged diff (HEAD → index) and an unstaged one (index → worktree). Actions go `start_hunk_op` → `run_hunk_op`; in the background `hunk::apply_hunk` **re-reads both sides, recomputes with the same `line_hunks`, and only proceeds if an identical hunk exists** (`HunkError::Changed` otherwise). It builds a single-hunk patch from raw bytes (≤3 context lines, never crossing neighboring hunks, `\ No newline at end of file` when needed) and runs `git apply --cached` / `--cached -R` / `-R`. Lines are split on `\n` with line endings kept, same as `line_hunks`.

### Go to definition (`core/symbols.rs`, `views/code_nav.rs`)

No language server: a per-worktree "name → definitions" index from `git ls-files`, using one definitions-only tree-sitter query per language, refreshed incrementally by mtime on a background copy. The current file is parsed from editor contents. Ranking: same file > modules mentioned in import / `use` / `from` lines or qualifiers before the cursor > same directory > nearby directories; ties show a picker. The editor's `DefinitionProvider` drives ⌘-hover / ⌘-click / F12, but navigation is taken over by gtree (`show_document`, targets encoded as `gtree:def/<n>`, `window.defer` because the editor is mid-update). Because the editor's own ⌘-click breaks after scrolling past one screen, the outer `FileEditor` also handles ⌘-click (`cmd_click_definition`, deduped via `NavCtx.jumped_at`) and ⌘-hover underlines (`cmd_hover_definition`, `code_nav::offset_at`).

### Images in the terminal

gpui-term exposes extra link patterns (`Terminal::set_link_patterns`), a ⌘-click handler (`TerminalView::set_link_handler`) and a link filter (`set_link_filter`, so non-existent `file:line` matches are neither underlined nor opened in a browser). gtree adds image paths and `[Image #N]` (resolved to Claude Code's `/tmp/claude-<uid>/<dir>/<session>/images/N.png` via the tab's session id; falls back to "not found" if that layout changes).

## UI localization (i18n/ + prefs.rs)

English / 日本語 / 中文.

- `crates/gtree-ui/src/i18n/`: one file per UI area, each with a struct (one field per string) and `EN` / `JA` / `ZH` consts, assembled into `Strings` in `mod.rs`. **A missing translation is a missing field = compile error.** Parameterized strings are `fn(..) -> String` fields. `GitOp` names use one exhaustive `match` per language.
- Access: `crate::i18n::t().graph.copy_hash`. The current language lives in an atomic, not on `App`, so background threads and window-less subcommands can use it.
- Default: `GTREE_LANG=en|ja|zh` > `language` in `~/.gtree/settings.json` > macOS preferred language (`ja*` / `zh*` / else English).
- `prefs.rs`: read-modify-write of the whole JSON (temp file + rename), unknown keys preserved, failures fall back silently.
- Switching (`i18n::set_language`): update the atomic, write settings, re-install the menu bar (`app::install_menu_bar`), `cx.refresh_windows()`. `InputState` placeholders are reset by `RootView::sync_placeholders`.
- Hard-coded Chinese strings coming up from gtree-core / gtree-net are mapped in the UI layer (`i18n::core_message`, `i18n::agent_detail`, `Network::via`); unknown ones are shown verbatim.
- Not translated: logs, comments, tests, ledger records, git output, CLI output.
- **Text sent to agents** (collision warnings, session-start context, messages, MCP descriptions / results, ask prompts) does not use `t()`: gtree-net has Chinese and English versions selected with `gtree_net::tr(zh, en)`, driven by the process-wide `gtree_net::set_english` (Chinese UI → Chinese, otherwise English). Logic that inspects text must accept both forms (e.g. `[自动]` / `[auto]` in `guard::is_auto`).
- New string: add a field to the area struct and fill all three consts; English follows macOS HIG (Title Case menus, sentence case buttons).

## First-run onboarding (views/onboarding.rs, clip_player.rs, backdrop.rs)

- State is a Global (`Onboarding`), like `SettingsPanel`, because settings and update checks need it without a RootView.
- Lifecycle: `init_first_run` decides **before** the window is created (`decide` is pure, tested), since opening a repo writes `recent.json`. `start_pending` captures the window after 250ms (`capture::own_window_rgba`, downscaled), then blurs it in the background (`backdrop::looks_usable` rejects blank / white captures, e.g. when the screen is locked). While fully covering (`covers_main`), RootView's render returns only backdrop + card, not the main UI. `close` writes `"onboarding": 1` and releases textures.
- Animations use the damped interpolation (k=0.22, 16ms, ε=0.004).
- `ClipPlayer` (own Entity) decodes animated WebP **one frame at a time** in the background and `drop_image`s old frames; `img()` on an animated image would decode all frames into memory and redraw the whole window every frame. Plays only while the window is active.
- `cx.reduce_motion()` is always false on macOS; gtree reads `NSWorkspace.accessibilityDisplayShouldReduceMotion` itself.
- Assets: `assets/onboarding/*.webp`, embedded by build.rs as `onboarding_clip(name)`.

## Auto-update (updater.rs + app.rs)

Only release builds check (bundle id `com.dobbylab.gtree`, launched from a `.app`); dev builds and `cargo run` never do.

- 10s after launch and every 6 hours, fetch the `latest.json` manifest (download proxy first, then the GitHub release `releases/latest/download/latest.json`). Proxy requests carry an anonymous stats header (`telemetry.rs`: random device id, version, arch, macOS version), sent only after the first-run notice card (`views/privacy_card.rs`) has been shown; disable with `GTREE_NO_TELEMETRY=1` or `~/.gtree/telemetry-off`.
- A newer `x.y.z` (vs `CARGO_PKG_VERSION`) shows an update card (`views/update_card.rs`, global `UpdateState`).
- Install: temp dir **next to** the `.app` (same volume for atomic `rename`) → curl → sha256 check → `ditto -x` → verify bundle id and version → swap old / new (restore on failure) → a `sh` waits for this process to exit, then `open`s the new app; `cx.quit()`.
- System tools only (no HTTP / TLS / zip crates). `GTREE_UPDATE_URL` overrides the manifest (`file://` for tests); `GTREE_NO_UPDATE=1` disables.
- App Translocation (running from a quarantined download location) makes the bundle read-only; `updater::install` detects it and tells the user to move the app. Anything that records gtree's own location must skip translocated paths.

## Agent collaboration network (gtree-net + state/network.rs + views/network.rs)

Design: [agent-network.md](agent-network.md). Agent abstraction: [agent-provider-framework.md](agent-provider-framework.md).

- **Ledger** `~/.gtree/gtree.db` (`GTREE_DB` overrides). Writers: the UI (projects, ask / delegate from the UI), hook processes (`gtree agent-event` event log), MCP servers (look / ask links). WAL + busy_timeout, short transactions. Project roots are normalized to the main repo (`Ledger::upsert_project`).
- **Pruning** (`Ledger::prune_old` via `memory::prune`, at most daily, timestamp `~/.gtree/last-prune`): events 30 days, edit records 7 days, links 90 days; ask links with a fork id are kept forever. `VACUUM` only when >20% free pages.
- **Change signature** (`Ledger::signature`): triggers bump `meta.links_rev` / `meta.tasks_rev` on every change, so the UI checks one row.
- **Notifications and Dock badge** (`notify.rs`, `views/agent_watch.rs`): the 2s `agent_watch` loop notifies on new "waiting for you" (not on the first round, not if you're looking at it, debounced 10s per worktree) and computes the pending count (waiting + unacknowledged errors). From a `.app`: `UNUserNotificationCenter` (id `wait:<worktree>`, clicks go through `PENDING_JUMP`); a bare binary has no bundle id and falls back to osascript. **Only the UI sends notifications**; global hooks never do.
- **Settings panel** (`views/settings/`): a Global `SettingsPanel` drawn by RootView on top. `mod.rs` is the shell (sections, searchable items, animations, key interception), `pages.rs` produces `Block`s per section (block index = scroll index), `search.rs` is pure. Strings in `i18n/settings_nav.rs`.
- **Collaboration view**: refreshes every 3s while visible. Two-step load: `load()` (git + agent state + ledger deps and links), then `enrich()` (re-scan deps, refresh session index for "which worktrees can be asked"). Rendering does no IO — paths are canonicalized once into `NetworkState::canon` (`PathCanon::same`); never call `look::same_path` in render. Per-project worktree lists are cached by `.git` signature (`look::worktrees_cached`, 60s fallback).
- **"Pending" messages**: tells are delivered by session id; anything that reports "not yet delivered" must first check the recipient session is still alive (`NetworkState::live_sessions`). Before sending a new automatic "done" notice, older undelivered ones between the same pair are dropped (`Ledger::drop_pending_turn_done`).

### Installing agent integrations (shared rules)

Claude Code (`claude_integration.rs`), Codex (`codex_integration.rs`) and Antigravity (`antigravity_integration.rs`) implement `agent_providers::AgentIntegration`.

- **Fail-open, guaranteed by the script layer.** A hook must never affect the agent. Each agent / event has its own valid pass-through response, defined in `gtree_core::hook_adapter::Contract` (`HookAdapter::contract`; tests check every reply conforms):

  | agent | event | pass-through | validation |
  |---|---|---|---|
  | Claude Code | all | `{}` | single-line JSON object |
  | Codex | all (SessionStart / UserPromptSubmit / PreToolUse / PermissionRequest / PostToolUse / Stop) | `{}` | single-line JSON object |
  | Antigravity | PreToolUse | **no neutral value — not registered** | `decision` required: allow (= auto-approve) / deny / ask / … |
  | Antigravity | Stop | `{"decision":"stop"}` | `decision` ∈ stop / continue / block |
  | Antigravity | PostToolUse | `{}` | only `{}` |
  | Antigravity | SessionStart / PreInvocation | `{}` | single-line JSON object |

  Pass-through must be **neutral** (as if gtree weren't there: no approve, no block, no extra question; `Contract::neutral`). If an event has no neutral value, it is not registered (asserted in `hook_kit::command`) — hence no Antigravity PreToolUse; edits are recorded on PostToolUse instead. Antigravity's contract is embedded in its binary (`strings ~/.local/bin/agy | grep 'Input/Output Contract'`).
  Three layers of fallback: ① the command (`hook_kit::command`) drains stdin and prints the hard-coded pass-through if the script is missing; ② the script (`hook_kit::script`) hard-codes event → pass-through + timeout, calls gtree for at most `timeout − 2`s (watchdog `kill -9`), and replaces empty / multi-line / non-object / missing-field output with the pass-through; stdout gets exactly one JSON, no stderr, exit 0; ③ Rust subcommands (`edit-guard` / `session-context` with `--agent` / `--event`) emit `pass_response` on parse errors or panics. If gtree is deleted, the fixed entry `~/.gtree/bin/gtree` exits 0 silently and the script passes through.
- **Install only what the user clicked.** Connecting Claude Code installs only Claude Code. On launch, release builds (`claude_integration::on_launch` → `AgentIntegration::auto_upgrade`) only upgrade integrations already installed with outdated scripts.
- **Respect manual removals.** Installed entries are recorded (`known_hooks`, plus `"mcp"` for Antigravity). Entries in the record but missing from the agent's config were removed by the user: not reported as broken, never re-added by repair / upgrade.
- **Clean uninstall**: remove only gtree's own entries (identified by full script path), its known script files (directory only if empty), MCP registration, `*.gtree.bak` backups and records; drop keys left empty; delete files gtree created that end up `{}`. Each integration has an "install then uninstall = identical semantics" test. `uninstall.rs` iterates all providers; it deletes `~/.gtree` and preferences only after the process exits (a running gtree would recreate them).
- Invalid JSON in another tool's config → refuse to modify. Back up to `*.gtree.bak` first.

### Claude Code integration

`gtree install-claude` / `uninstall-claude` and the settings panel share `claude_integration.rs`. Install: write `agent-hook.sh`, `session-context.sh`, `edit-guard.sh` (generated by `hook_kit`, calling `~/.gtree/bin/gtree`) into the install dir (default `~/.claude/gtree`) → back up `~/.claude/settings.json` → remove own old entries → add enabled entries from the `HOOKS` table → remove scripts at old locations → `claude mcp add -s user gtree -- <gtree> mcp`. Each step returns a structured `Report`, translated by the caller.

- Events registered in `HOOKS`: SessionStart (state + context), UserPromptSubmit, PreToolUse (`Edit|Write|MultiEdit|NotebookEdit|Bash|Task` reported; edit tools also get the collision check; Bash also gets a check that intercepts `git worktree add` once per session per repo and suggests reusing an idle worktree; `mcp__gtree__read_message` gets one that makes Claude Code show its own confirmation before a teammate's message is read), PostToolUse (Bash), Notification, Stop, StopFailure, SessionEnd.
- **Own entries** = entries containing the full path of a gtree script under any directory ever installed to — never a directory prefix (a user may choose `~/.claude` itself). Other tools' and the user's entries are never touched. Use exact `PreToolUse` matchers, never `*`.
- **Record** in `~/.gtree/settings.json` → `claude_integration`: `dir`, `past_dirs`, `disabled_hooks`, `installed`, `known_hooks` (hooks added in newer versions show as `NewHooks` and are auto-installed on launch), `created_settings`.
- **Status** (`status()`, reads a few small files): installed = own entries present; needs update = disabled entries present / old-location entries / scripts missing / script points to something other than the fixed entry / script or command differs from the current template / unreadable settings. **Changing the script template makes every installation "needs update"** (release builds auto-upgrade on launch). MCP is checked separately (`mcp_status`, slow, in the background).
- **Fixed entry `~/.gtree/bin/gtree`**: a one-line `exec` script, so moving the `.app` doesn't break hooks; exits 0 if the program is gone. Only release builds repoint it on launch (`on_launch`); dev builds never touch it. Translocated paths are skipped.
- **Agent context**: SessionStart runs `session-context.sh` → `gtree session-context`, injecting who is working elsewhere and this project's dependencies (reads state files and the ledger only; must finish well under the 5s hook timeout). It also lists **reusable worktrees** (`look::reusable_note`, `worktree::reusable`): merged into main, no uncommitted changes, no session using them / HEAD unchanged for 2h, not in a temp dir, with a `git switch -c <new> origin/<main>` hint. "Merged" is read from files the UI writes (`<git common dir>/gtree/merged-branches` and `mr-merged-branches`), falling back to a single `merge-base --is-ancestor` — never trial merges inside a hook.

### Edit collisions and agent-to-agent messages (`gtree-net/guard.rs`, `gtree edit-guard`)

- `agent-event` records file-editing tool calls into the ledger `edits` table (session, worktree, relative path). A separate PreToolUse hook matching only edit tools checks whether another **live** session in the same worktree edited this file within 30 minutes and after my last edit; if so it returns `additionalContext` (no `permissionDecision`: never blocks or prompts). Per agent: Claude Code uses the Edit / Write tools, Codex `apply_patch` (paths parsed from the patch, `agent::patch_files`); Antigravity has no PreToolUse, so edits are recorded afterwards on PostToolUse and warnings / messages are injected on PreInvocation.
- **Files changed by Bash** (Claude Code, Codex): PreToolUse(Bash) stores the start time (ms) in `~/.gtree/bash/<session>`; PostToolUse runs `git status --porcelain -z` and claims uncommitted files modified after that time. Antigravity's `run_command` has no start time, so its file changes are not attributed.
- **Messages** (MCP `tell`): a `links` row with action = tell, status = pending. `edit-guard` delivers pending messages via `additionalContext` on the recipient's PreToolUse (edit) / PostToolUse (Bash) / UserPromptSubmit (PreInvocation for Antigravity) and marks them done; on Stop, if someone awaits a reply, it returns `decision: block` with the messages. Automatic notices (`[auto]` / `[自动]`) are delivered but never block.
- `record_and_notify`: the session whose file was changed by someone else also gets an automatic notice. `guard::on_stop`: on Stop, sessions that exchanged messages in the last 30 minutes get "I finished this turn, changed …". Bash errors mentioning another live session's half-finished file suggest using `tell`.
- `who_touches` lists per-session edits (last 2h); sessions refer to each other by the first 8 chars of the id (`guard::short`).

### Codex integration (`codex_integration.rs`)

- Hooks are Claude-compatible; scripts live in `~/.codex/gtree/`, `agent-event` gets `--agent codex`. Installed into global `$CODEX_HOME/hooks.json` (default `~/.codex`; repo-level config doesn't apply; `codex exec` runs no hooks). Each command is wrapped as "run if the script exists, else return `{}`". Registered: SessionStart (state + context), UserPromptSubmit, PreToolUse (`Bash|apply_patch|request_user_input`; `apply_patch` also gets the collision check), PermissionRequest, PostToolUse (Bash), Stop.
- **Trust via Codex's app-server**: `codex app-server` → `initialize` → `hooks/list` (keys, `currentHash`, `trustStatus`) → `config/batchWrite` upsert `hooks.state` → `hooks/list` to verify all trusted (~2s). Only if that fails, fall back to computing the hash and editing `config.toml` (`[hooks.state."<path>:<event>:<group>:<handler>"]`, sha256 over the sorted-key JSON). Trust is positional: our groups are replaced in place, new ones appended; when removing our groups shifts others, their trust state is moved (`others_moved` + `rename_state_blocks`).
- Repos opened in gtree are added as trusted Codex projects (`trust_project`). PreToolUse `request_user_input` counts as "waiting". No Notification (approval = PermissionRequest), no SessionEnd. `apply_patch` paths are parsed from the patch (`agent::patch_files`). MCP subprocesses find their session by walking up to the codex process (`mcp::session_by_agent_pid`). Stop's `last_assistant_message` is the turn summary.

### Antigravity integration (`antigravity_integration.rs`)

- Hooks go into `~/.gemini/config/hooks.json` (`GTREE_AGY_CONFIG_DIR` overrides), reading and writing only the top-level key `"gtree"`; MCP is registered in `mcp_config.json` in the same directory under `mcpServers["gtree"]` (with `GTREE_AGENT=antigravity`). Scripts live in `~/.gemini/config/gtree/`.
- Registered: SessionStart (state + context), PreInvocation (state + collision warnings / messages), PostToolUse (`edit_file|write_file|run_command`, report only, always outputs `{}`), Stop (state + block while someone awaits a reply).
- Cost of having no PreToolUse (see the contract table): files changed by `run_command` and agy's `ask_question` ("asking you") are not recognized.
- The terminal title carries no session info, so tab names and session restore use agy's own prompt log (`history.jsonl`, `AgentProvider::prompt_log`).

### Ask

`ask::target_of` uses the session id from hook state, else the session index. Only **Claude Code** sessions can be asked for now (`claude -p --resume <session> --fork-session`). The fork runs in the other session's working directory with `GTREE_FORK=1`: its MCP refuses to ask further and its hook events are ignored (they would overwrite the other worktree's state). Fork session ids are stored in the ledger so history can hide them.

## Built-in iOS Simulator (crates/gtree-sim + gtree-net sim_*.rs + views/sim_*.rs)

Agents call MCP tools (`sim_open`, `sim_list_devices`, `sim_tap`, `sim_swipe`, `sim_type`, `sim_button`, `sim_screenshot`, `sim_install`, `sim_launch`, `sim_terminate`, `sim_open_url`, `sim_shutdown`, `sim_build`, `sim_describe_ui`, `sim_wait_visible`, `sim_wait_idle`, `sim_logs`, `sim_crashes`, `sim_app_data`); gtree opens a simulator dedicated to the worktree and shows it live in the right panel's "Simulator" tab, where the user can also click and drag.

- **Not a simulator implementation**: devices are Xcode simulators (CoreSimulator). gtree reads the main display's IOSurface (`descriptor.framebufferSurface`) and sends touches / keys via SimulatorKit's Indigo HID (`SimDeviceLegacyHIDClient`) — **no macOS permissions**, no Simulator.app. Private APIs are guarded with `respondsToSelector`; ObjC exceptions are caught with `objc2::exception::catch`. Device IO ports are cross-process proxies, so `objc.rs` uses hand-typed `objc_msgSend` instead of `msg_send!`; blocks need signatures (`RcBlock::with_encoding`).
- **Ownership**: devices named `gtree · <project>/<worktree> · <model>` (plus ` · iOS x.y` when needed), registered under `~/.gtree/sim/`. Only devices registered there and still prefixed `gtree · ` are touched; renaming = user takes over. `~/.gtree/sim/.lock` (flock) prevents duplicate creation.
- **Own device set** `~/.gtree/sim/devices` (`<GTREE_SIM_DIR>/devices`), so Simulator.app doesn't pop windows for them. Every simctl call needs `--set` (use `simctl::run`); private-framework lookup uses `deviceSetWithPath:error:`. xcodebuild doesn't see these devices, so builds use a generic destination. Cleanup: `xcrun simctl --set ~/.gtree/sim/devices delete all` plus `~/.gtree/sim/*.json`. Legacy devices in the default set are migrated by creating a replacement and shutting the old one down — never deleting it (`registry::migrate_legacy`).
- **Current device and switching**: registry entries carry `device_type`, `runtime_id`, `selected_at`; the max `selected_at` is current (`registry::current_of` / `for_workdir`). Switching (`sim_tools::switch` / `switch_device`) resolves model / runtime from `simctl::catalog`, reuses or creates the variant (`registry::ensure_variant`), selects it and shuts down the previous current device (determined **before** creating the new one).
- **Unavailable models** (`gtree_sim::models`): `classify` (pure, tested) sorts iPhone / iPad models into usable and `unusable` with a `Blocked` reason: `NeedXcode`, `NeedRuntime`, `BrokenRuntime`, `NeedOldRuntime`. The `NEWER_MODELS` table in `models.rs` must be updated for each new Apple device / Xcode, citing official Apple sources in comments; never guess versions. Runtime download (`gtree_sim::download`) runs `xcodebuild -downloadPlatform iOS` in its own process group with progress parsing; `GTREE_SIM_DOWNLOAD_CMD` substitutes a fake script for tests, `GTREE_DEBUG_SIM_RUNTIMES` fakes the runtime list.
- **Limit**: at most 3 gtree devices booted (`registry::MAX_BOOTED`); the least recently used is shut down.
- **Process split**: each MCP process drives the private frameworks itself; the UI reads frames and sends mouse touches. They communicate only via the registry (`show_at` asks the UI to show the panel; `RootView::start_sim_watch` polls per `sim_poll_plan`). Tools work without the UI.
- **Coordinates are points** (e.g. 393×852); screenshot pixels = `sim_tap` coordinates. Action tools wait for the screen to start changing (≤0.6s) and then settle (seed stable 300ms, ≤2.5s total) before attaching a screenshot.
- **Text input** uses `simctl pbcopy` + ⌘V (per-key input gets stuck in IME composition).
- **Accessibility tree** (`gtree_sim::ax`, `ax_read.rs`; MCP side `sim_ui.rs`): `AXPTranslator` translates the app's elements into lazily-read `AXPMacPlatformElement`s; each attribute read calls back into a runtime-registered delegate (`GtreeAXBridgeDelegate`), which forwards to `-[SimDevice sendAccessibilityRequestAsync:…]` and blocks (≤3s). Reads must never happen on the main thread and are serialized by a process-wide lock; each translation needs `setBridgeDelegateToken:` (UDID). `sim_tap` can target text / id / role (+ index) with fuzzy suggestions; before tapping by element and after `sim_wait_visible`, wait for transitions to settle (UIKit ignores taps mid-transition).
- **Live view** (`SimScreen`, own Entity): a 16ms background tick checks the IOSurface seed, copies the frame only when it changed (seed equal before and after the memcpy), box-downsamples to ≥560 wide, hands a BGRA `RenderImage` over and `drop_image`s the old one. Drops to 10Hz after 2s idle. Mac keyboard: function keys are translated to HID in `on_key_down`; ordinary characters go through `EntityInputHandler` so IMEs work.
- **`sim_build`**: find `.xcworkspace` / `.xcodeproj` at the worktree root or one level down, pick the scheme from `xcodebuild -list -json`, then `xcodebuild -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' -derivedDataPath <dd> COMPILER_INDEX_STORE_ENABLE=NO ARCHS=<host> ONLY_ACTIVE_ARCH=YES build` (retry without `ARCHS` if the project excludes the host arch). Derived data: `~/Library/Caches/gtree/build/<worktree>-<hash>` (`GTREE_SIM_BUILD_DIR`). Boot runs in parallel. On failure only `error:` lines with context are returned (≤60 lines) plus the log path; on success the `.app` is installed, launched, shown, and screenshotted.
- **Installability check** (`build::inspect_app`): `CFBundleSupportedPlatforms` must include `iPhoneSimulator` and Mach-O `LC_BUILD_VERSION` platform must be 7; .ipa / device / Mac builds get a clear reason. Shared by `sim_install`, `sim_build` and drag-and-drop install (`views/sim_drop.rs`, an `opacity(0)` layer revealed by `drag_over::<ExternalPaths>`).
- **Logs, crashes, app data** (`gtree_sim::{applog, crash, appdata}`, `gtree-net/sim_inspect.rs`), all returning only recent, useful parts:
  - stdout / stderr: `simctl::launch` adds `--stdout/--stderr=<GTREE_SIM_DIR>/logs/<udid>/<bundle id>.log` (previous moved to `.prev.log`) and sets `SIMCTL_CHILD_NSUnbufferedIO=YES`. The simulator maps `/tmp` into the device's `data/tmp` (`applog::host_view`).
  - Unified log: `simctl spawn <udid> log show … --style ndjson --predicate …`, filtered to the app's own code, NSLog, Swift runtime, non-Apple subsystems and relevant faults.
  - Crash reports: `~/Library/Logs/DiagnosticReports/*.ips` (`GTREE_CRASH_DIR`), `platform == 7`, device identified by `coalitionName`; summarized with exception, reason, top 15 frames and the run's last stdout / stderr lines. Waits up to 20s for a report newer than the launch.
  - "App seems to have crashed": the launched pid is stored in the registry and checked via `proc_pidpath` around actions.
  - App data (read-only): container tree, plists via `plutil`, sqlite via read-only connection (single SELECT only, `sqlite3_stmt_readonly`), text paging. All paths go through `appdata::confine`.
- Non-macOS: `display` / `hid` are cfg'd out; when `gtree_sim::supported()` is false, MCP lists no sim tools and the UI has no tab.

## Phone remote access

Product and protocol: [mobile.md](mobile.md). `gtree-remote` is synchronous threads (no tokio) and knows nothing about GPUI; the UI implements `Host` and pushes agent state (all three agents) with `Server::set_agents`.

### Conversation view (gtree-core/convo.rs → gtree-remote/convo.rs → gtree-ui/remote/convo.rs, views/say.rs)

```
transcript jsonl ──gtree_core::convo──▶ ConvoEvent ──remote/convo.rs (reader thread)──▶ JSON ──WS /api/convo/<tab>──▶ phone
  ▲ hook state (transcript path, tab)    phone say / key / img ──▶ remote/convo.rs::handle ──▶ RootView::say_to_tab_with ──▶ terminal
```

The conversation view reads **Claude Code** transcripts (paths validated under `~/.claude/projects`).

- `gtree_core::convo`: `parse_line` (type whitelist), `Tail` (incremental by byte offset; shorter file → `epoch + 1`), `start_of_turns_before` (scan backwards in 64KB blocks), `skills`.
- `gtree-remote::convo`: message format, cursors, chunked image upload (`ImgUpload`, ≤8MB).
- `gtree-ui/remote/convo.rs`: one `Sess` per watched tab, **file reading on its own thread**; the UI thread resolves the transcript (validated under `~/.claude/projects`), merges state and handles input.
- `views/say.rs`: the single entry point for typing into a terminal on someone's behalf (delegation, collaboration hand-over, resume, phone). Rules in `gate` (pure, tested) + `gpui_term::prompt::prompt_input` (ignores dim suggestion text) + bracketed paste. Images are sent by bracketed-pasting their paths, which Claude Code turns into image attachments.

### Permission prompts, push, devices

- **Permission prompts** (`cc_prompt`, Claude Code): parsed only when hooks say `Waiting`; only menus numbered from 1 with exactly one `❯` item. The phone sends a `Fingerprint` (sha256 prefixes of question / details / options); the desktop re-parses with `confirm_key` and only presses a key on match. Real samples in `cc_prompt_samples/` (re-capture after Claude Code upgrades with `capture.py`).
- **Web Push** (`push`): VAPID key `~/.gtree/push-vapid` (0600); RFC 8291 `aes128gcm`; ES256 JWT, 12h; only https endpoints of Apple / FCM / Mozilla / WNS; 404 / 410 → `PushError::Gone`. Subscriptions live in `Device.push` in `~/.gtree/remote-devices.json`. `/sw.js` is served from `mobile/prototype/sw.js`. `gtree_remote::notify` (pure) decides what to push (`waiting_items`, `rpc_cards`), dedupes by card + start time, skips foreground devices (`Server::foreground`). Payloads (`notify::payload`) contain only a title, fixed body and card id — no command or question text.
- **iOS app push** (`apns`): the app goes through a stateless push relay (`push-relay/`, Cloudflare Worker, self-hostable). The phone registers with the relay for a ticket and hands it to the desktop (`Device.apns`); the desktop encrypts the same payload with ChaCha20-Poly1305, signs the request with its identity key and POSTs `<relay>/v1/push`; 410 → `drop_apns`. Relay URLs must be https and resolve to public addresses. Test vectors: `push-relay/test/vectors.json`.
- **Device identity** (`ident`, `devices`): the E2E channel (`e2e::Channel`) carries the handshake `Binding`; `ident::verify` checks the hello's Ed25519 signature (`verify_strict`), the commitment, and computes a per-connection check code. Devices are looked up by `Claim` (`Signed` / `Unsigned` / `Internal`). Phone side: `remote/ident.ts`, keys in `device.ts`.
- **Web page served by the desktop**: `remote::web_root()` uses `GTREE_MOBILE_WEB` (dev) or `<App>/Contents/Resources/mobile-web` (needs `index.html`). `scripts/bundle-macos.sh` builds it with `scripts/build-mobile-web.sh` from the same commit and adds `.br` / `.gz` precompressed copies. The same build can be hosted by the relay; `Tunnel::pages()` tells the desktop, which then only forwards `/healthz` / `/__e2e__` (`hosted_allows`).
- **Native app shell** (`mobile/prototype/native`, crate `gtree-native`): exports `Keychain` and `Bonjour` modules to TSX; `available()` is false on the web, where TS falls back. Keychain: service `com.dobbylab.gtree.pairing`, `AfterFirstUnlockThisDeviceOnly`, not synchronizable; only connection config and device keys use it (`remote/secure.ts`, `remote/secret.ts`).
- **LAN discovery**:
  ```
  desktop remote.rs::start ──▶ gtree_remote::mdns::Advert ──▶ gtree_dnssd::Registration
        instance name = hex(HMAC-SHA256(pairing code, "gtree-mdns v1")[..8]), TXT only v=1, LAN interface only
  phone client.ts::discover ──▶ Bonjour.browse (gtree_dnssd::browse) ──▶ mdns.ts::routesFromFound (private IPv4, ≤4)
        ──▶ E2EChannel.addFound (only added to this round's candidates, not stored)
  ```
  Discovered addresses are hints only; handshake and signatures still apply. `GTREE_MDNS=0` disables, `GTREE_MDNS_LOCAL=1` is local-only (tests). Vectors: `remote/mdns-vectors.json`.

### Process rules

- **Keep awake**: at the end of each `agent_watch` round, if the remote server is on and (a phone is connected or an agent is working), hold the IOKit assertion `PreventUserIdleSystemSleep` (`keep_awake::set`, like `caffeinate -i`); release otherwise.
- **Only the main instance serves**: `remote::start` requires `open_request::listening()` and a release bundle (`updater::release_bundle()`); `GTREE_REMOTE=1` forces it for debugging (use a temporary HOME). A relay channel holds one desktop, so a second instance would kick the first.
- **Bounded waits on the UI thread**: server shutdown uses non-blocking accept polled every 40ms and waits at most 500ms before detaching; tunnel drop is bounded too. Any `join` / blocking wait on the UI thread must have a limit.
- **Request limits** (`http::read_request`): 15s total for headers + body; at most 16 connections from non-local IPs. Phone-page `message` listeners must check `e.source`.
- **Tailscale detection** (`gtree-remote/tailscale.rs`, `remote.rs::detect_tailscale`): **never execute binaries inside Tailscale.app** (it would launch the app and connect the VPN). ① `getifaddrs` for 100.64/10 → `Ready`; ② only then, a **standalone** CLI (`is_standalone_cli`: not inside a `.app` after `canonicalize`, not a `#!` wrapper) for `status --json` (3s timeout) to get the MagicDNS name; ③ otherwise check whether the app / CLI exists → `NotLoggedIn` / `NotInstalled`. Runs only when the user selects Tailscale or re-detects. `GTREE_TAILSCALE=missing|loggedout|<ip>[,<name>]` fakes results.
- Debug binaries show a "DEV" Dock badge (`notify::set_dock_badge`).

## Handoff: tasks that survive switching agents (core/task.rs, quota.rs + net/handoff.rs + views/handoff_card.rs)

Design: [handoff.md](handoff.md). The receiving agent can be any of the three.

```
hook (SessionStart / UserPromptSubmit / StopFailure) ── gtree agent-event ──▶ handoff::on_hook (same process, same ledger connection)
      attach session to task: first human prompt creates one / GTREE_TASK in env attaches / --resume keeps the id;
      interruption → interrupt; next prompt → resume
Stop ── gtree checkpoint (background) ── Ledger::record_turn (turns.task by session; timeline "turn" with summary + checkpoint)

entry: MCP handoff / gtree handoff <agent> / UI (banner, tab context menu)
  └▶ handoff::resolve_task (explicit id > caller's session > latest task on this worktree)
  └▶ handoff::prepare: previous agent still working → NeedsStop (MCP explains, CLI needs --force, UI puts it on the main button);
       else gather (ledger turns, human prompts, TODOs + last normal reply from the last 512KB of the transcript, git diff --stat) → task::brief (≤6KB)
  └▶ UI open: gui_rpc Cmd::Handoff → decision card → spawn_handoff (same worktree, first message = brief, env GTREE_TASK) → {tab, agent}
     → caller commits (records handoff, owner = new agent; session id filled by its SessionStart)
     UI not open: commit, then exec the target agent in place (AgentProvider::exec_argv, no shell)
```

- **Ledger tables**: `tasks` (id, workdir, goal, status, owner_agent / owner_session, created / updated, interrupt_kind, resume_at, transcript), `task_events` (task_id, ts, kind = start / turn / handoff / interrupt / resume / done, agent, session, detail, checkpoint), `turns.task`. "Which task a session belongs to" = its latest row in task_events (`task_events_session` index). Tasks idle 90 days are pruned.
- **Cost**: hooks only do work on three low-frequency events; PreToolUse is untouched. No new polling or timers. Availability (`AgentProvider::availability`) is read in the background only when the card opens, cached 60s.
- Delegated helpers carry `GTREE_TASK_ROLE=assist` and are recorded as assist events that don't change the owner (`Ledger::is_helper`).
- UI state is a Global (`HandoffUi`). MCP tools: `handoff` (needs the UI; otherwise suggests `gtree handoff`) and `task` (timeline, ≤100 per page).

## Delegation and agent plugins (gtree-net/gui_rpc.rs, orchestrate.rs, plugins.rs + views/gui_rpc.rs)

Agents directing other agents = **primitives** (gtree) + **plugins** (workflows composed from primitives). All three agents can be delegated to and can delegate through the same `gtree mcp`.

```
agent  ──MCP──▶ gtree mcp ──┬─ wait_tab_idle / read_tab_result: state files + transcript only (orchestrate.rs), works without the UI
                            ├─ list_tabs / read_tab_screen / open_agent_tab / send_to_tab / request_approval / interrupt_tab
                            │     └─ gui.sock v2: one line {"v":2,"rpc":Cmd} → executed on the UI main thread → one line Reply
                            │         needs a user click → Pending{id}; UI writes ~/.gtree/rpc/<id>.json, MCP polls; Esc → Withdraw
                            └─ plugin tools: /bin/sh <plugin>/run.sh (process group), scripts call back via `gtree call <tool> k=v`
```

- **Approval is enforced by the UI** (`views/gui_rpc.rs`): `OpenTab` / `SendInput` always go to a pending list (Global `RpcState`) with a card, whatever the caller says; cards show only while the requesting process lives. The phone can approve too (`rpc_cards` → `/api/agents` `delegates`; `POST /api/delegate` → `Host::decide_delegate`). Card click, ⌘↩ and phone all go through `RpcState::take` — only the first wins (phone gets 409 `gone`). "Always allow" is not offered on the phone.
- **Finding the UI**: `GTREE_SOCK` (injected into embedded terminals) first, then release / dev sockets; path rule `gui_rpc::socket_for` is shared.
- **Channel hardening**: `~/.gtree` 0700, socket 0600; requests ≤ `MAX_LINE` (512KB); random pending ids plus a random `nonce` checked by `read_result`; `ReadScreen` needs no card but the caller must be identifiable as an agent from the socket peer.
- **Detecting "done"** (`orchestrate::wait`): hook state Idle, or Waiting with `IDLE_WAIT_MESSAGE` = done; other Waiting = needs a human, return immediately. Because "not started yet" and "already done" both look idle, the dispatch time is recorded (`~/.gtree/rpc/kicks/<tab>`, cross-process) and a turn after it counts as done. Esc interrupts don't fire Stop, so after 45s of hook silence (`STALE_ASK_SECS`) the UI's title-only state (`list_tabs` `title_state`) is consulted.
- **Guards** (`check_limits`, before and after approval): delegated tabs export `GTREE_DELEGATE_DEPTH=<n>`; depth ≥ `MAX_DEPTH` (2) is refused. Since env vars can be altered, the UI derives depth itself (`LOCAL_PEERPID` → `agent_origin_of` up the process chain to claude / codex / agy → hook state → `RpcState.delegated`) and takes the max. ≥ `MAX_ACTIVE` (4) working delegated tabs is refused.
- **Ledger lifecycle**: written by the MCP process: `Pending` → `Running` → `Done` / `Failed` (from `wait_tab_idle`) or `Rejected`. If the requester isn't waiting, the delegate's background `gtree checkpoint` posts an automatic "done + summary" (`orchestrate::on_delegated_turn_done`). All finishes go through `Ledger::finish_running_link` (first writer wins). Closed delegated tabs are marked `Failed` by a 10s sweep.
- **Always allow**: preference `delegate.trusted`, lines of "source project root \t target project root". The source is determined by the UI (`Peer::of`); unidentifiable sources always get a card without "always allow". Trusted `SendInput` only applies to tabs in `RpcState.delegated`.
- **Trust prompt**: when answering Claude Code's "trust this folder" for an approved new tab, move to "Yes, I trust this folder" first — the default is "No, exit" (`trust_prompt`).
- **Plugins** (`plugins.rs`): only from `~/.gtree/plugins/` and built-ins (compiled in, extracted to `~/.gtree/plugins/.builtin/`); **never from repositories**. User plugins override built-ins of the same name; names can't clash with built-in tools. Arguments as `GTREE_ARG_<UPPER>`; the current gtree is first on PATH. Directory changes trigger `notifications/tools/list_changed`.

## Opening paths from outside (open_request.rs + cli_install.rs + views/open_paths.rs)

```
gtree <path>[:line[:col]] (main.rs → open_request::run_cli)
    │ resolved against the caller's cwd, one JSON line {"v":1,"open":[{path,line,col}]}
    ▼ Unix socket ~/.gtree/gui.sock (release) / gui-dev.sock (dev); $GTREE_SOCK first inside embedded terminals
open_request::serve (UI thread, replies "ok") ─────────────────────┐
Finder "Open With" / open -a (app.on_open_urls, file:// URLs) ─────┼─→ async_channel → app::dispatch_open
⌘-click path:line:col in the embedded terminal ─────────────────────────────────────→ RootView::open_requests
```

- **Who listens** (`should_listen`): debug / snapshot instances don't (`background::enabled()`); `GTREE_LISTEN=1/0` forces. If the socket file exists and accepts connections, another instance owns it; if not, it's stale and recreated. Removed on exit (`cleanup`).
- **Socket path** (`socket_for`, shared by server and client): if `~/.gtree/gui.sock` exceeds the Unix socket limit (104 bytes incl. NUL), use `/tmp/gtree-<uid>/<first 8 of sha256(HOME)>-gui.sock` (fixed `/tmp`, not `$TMPDIR`, so Finder-launched and terminal environments agree); the directory must be 0700, owned by the user, not a symlink.
- **Client can't connect**: a `.app` is launched with `open -a <bundle>`; a bare binary is spawned detached; retries every 250ms for up to 30s until the UI replies `ok`.
- **UI side** (`views/open_paths.rs`): finds the project root (`discover_workspace_root`, canonicalized — the same repo can arrive as `/tmp/x` and `/private/tmp/x`) and worktree (`worktree_of`) in the background; folders open / switch the project, files additionally open at line / col once the worktree switch has happened (20s timeout); non-git files open in a file window.
- **PATH**: embedded terminals prepend `~/.gtree/bin` and set `GTREE_SOCK`. For system terminals, `cli_install.rs` (`gtree install-cli --auto`, and once on first release launch via `cli_install::auto_install`, recorded as `cli_auto_installed`) symlinks into the first of `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/bin` that is on the **login shell's** PATH (`cli_install::login_path`), free, and writable; otherwise it appends a marked PATH line to the shell config (never creates a new `~/.bash_profile`). Uninstall removes only its own symlinks and marked lines. Tests must set `GTREE_CLI_BIN_DIR` and a temporary HOME.
- **Terminal links**: `FILE_POS_PATTERN` (needs an extension, optional `:line:col`) plus `set_link_filter` requiring the file to exist.

## Timeline, snapshots, AI annotation

- **Timeline** (replaces snapshots): each agent turn is a row in the ledger `turns` table; changes are stored as checkpoints at `refs/gtree/agent/<session>` (see [agent-network.md](agent-network.md)). The UI reads `turns_for_workdir`; selecting a turn computes the tree diff `<checkpoint>^..<checkpoint>` (`compute_ref_diff`) into `snap_files`, reusing the diff list and content view. A checkpoint's parent is the first of (latest checkpoint in this worktree, this session's previous checkpoint, HEAD) that has the current HEAD as ancestor, so a new session's first turn doesn't claim the previous session's uncommitted changes. Restore (`memory::restore`) writes back only files changed in that turn; it doesn't touch the index or branch. Agents read the same data through the MCP tools `history` (recent turns on a worktree) and `recall` (search turns across all projects).
- **Legacy snapshots**: 5-slot ring per worktree of uncommitted changes, with compare and rollback. No longer recorded by hooks; `gtree snapshot` and existing data remain, with a read-only entry in the timeline.
- **AI annotation** (gtree-ai, not wired in): lazily generate one-line summaries for unlabeled turns from their diff, concurrently with a limit (default 5), written back as they complete.

## UI plugins

Two kinds of plugins: **UI feature plugins** (here, `crates/gtree-ui/src/plugins/`) and **agent plugins** (see "Delegation and agent plugins"). Settings → Plugins lists both.

UI feature plugins are built-in features that can be toggled individually:

- **Markdown preview**: gpui-component's `TextView::markdown`, rendered from the editor's current content (source / preview state in `RootView.md_source`, preview by default). Wide code blocks scroll horizontally via a patch in `vendor/gpui-base` (`text/node.rs`); wide tables use the component's own `TextViewStyle::table` overflow.
- **PDF preview** (`plugins/pdf.rs`): CoreGraphics (`CGPDFDocument` → bitmap context) on a background thread. `PdfView` is its own Entity, renders only visible pages, keeps at most 8 `RenderImage`s and `drop_image`s the rest (not `img(path)`, whose global cache never evicts). Not supported on Windows / Linux yet.
- Toggles are stored in `~/.gtree/settings.json` as `plugin.<id>` (0 / 1, absent = on); `plugins::viewer_for(path)` picks the viewer. Disabled plugins don't appear in the file view or ⌘⇧P.
- **Future downloadable plugins** (large libraries) will be separate executables, downloaded on "Install" with signature verification and spoken to over stdin / stdout — no in-process dynamic loading (Rust has no stable ABI).

**Command palette (⌘⇧P)** shares the ⌘P overlay: input starting with `>` searches commands. Commands are the actions behind menus / shortcuts (`quick_open::commands`); executing one returns focus to the root view and calls `window.dispatch_action`, the same path as a keystroke. Only commands available in the current context are listed. Plugin commands are added here too.
