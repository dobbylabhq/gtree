# Feature status

> 中文版: [status.zh-CN.md](status.zh-CN.md)

What gtree can do today, from the user's point of view.

## Worktrees and the sidebar

| Feature | What you get |
|---|---|
| Projects and worktrees | Open several repositories (or plain folders) side by side; each project lists its worktrees with branch, ahead/behind and uncommitted count. Rename and drag-reorder projects; collapsed/expanded state and open projects are restored after restart |
| Agent status at a glance | Animated icons on every worktree row and terminal tab: spinner = working, bell = waiting for you, red cross = error, grey robot = open but idle. Works from hooks and from Claude Code's terminal title, so it works even without hooks |
| Several agents per worktree | With 2+ agents on one worktree, each gets a sub-row (status + tab name) you can click to jump straight to its tab; long lists collapse to "n more · k waiting for you" |
| Jump to the right tab | Clicking a waiting row, an Inbox entry, a notification or "Take a look" switches to the exact terminal tab that asked, focused and ready for input |
| Collapsed projects stay useful | Collapsed projects still show worktrees with active agents; switching back doesn't expand them |
| MR status per branch | Each branch shows whether its MR/PR is open, merged or closed (via your logged-in `glab` / `gh`; gtree never touches tokens). Squash-merged branches move to "Merged" |
| AI temporary workspaces | Worktrees agents create for themselves are grouped and folded |
| Simulator in use | Rows show which worktree has a gtree simulator running and what the agent just did on it |
| Ports | A counter next to Settings lists ports opened by your projects: which program, which worktree, whether anyone still uses it (AI, a tab, another terminal, nobody). Stop unused ones in one click; needs no extra permissions |

## Each worktree's page

| Feature | What you get |
|---|---|
| Start page | An idle worktree shows its situation plus one-click push / pull / rebase / delete / create MR, and buttons to start an agent (Claude Code, plus any agent connected in Settings), a terminal or a file. Opening a view never starts an agent by itself |
| Git action feedback | Buttons show a spinner while running; failures get a plain-language explanation (untracked files would be overwritten, local changes would be overwritten, diverged branches, can't reach remote) with the full git output in a small scrollable box |
| Conflicts | Detects merge / rebase / cherry-pick in progress, lists conflicted files, offers abort / continue |
| Split panes | Up to 4 panes, split left/right/up/down, each with its own tabs; drag tabs or files to edges to split; layout remembered per worktree and restored. Same file in two panes shares one buffer. Files can open in a new window |
| Session restore | Agent tabs open when gtree quit (even after a crash or update) come back in place. Agents that were working continue automatically; ones that had been forced to stop ask before continuing. Can be turned off |
| Open from the terminal | `gtree .` or `gtree src/main.rs:20:5` opens in the running window (single instance) at that line and column. The `gtree` command is installed automatically (no sudo); also works via Finder "Open With" and the Dock |

## Inbox and agent collaboration

| Feature | What you get |
|---|---|
| Inbox | First screen answers "does anything need me?": waiting for you / worth a look / working now, keyboard-navigable. Agent-to-agent traffic hangs under the row it concerns |
| Project map | Projects linked by dependencies, worktrees and live agent conversations; pan and zoom like a map. Click any worktree to start a new session or ask the agent there (a fork answers; the agent isn't interrupted) |
| Agents can see each other (MCP) | After connecting, agents get tools like `who_is_working`, `who_touches`, `project_deps`, `history`, `recall` and `ask`; new sessions get a short briefing on who else is working |
| Agent memory | Every turn records the prompt, the agent's conclusion and changed files, plus a checkpoint that never touches your branches or index. New sessions know where the last one stopped |
| Collision warnings in one worktree | When two sessions share a worktree, an agent about to edit a file the other just changed is told to re-read it and ask you how to split the work. Covers edits made via Bash too |
| Agents talk to each other | Agents can leave each other messages (`tell`); the recipient sees them at its next tool call or prompt. Sessions waiting for a reply read it before stopping; when work agreed on is done, the other side is told |
| Reusable worktrees | Agents are told which existing worktrees are free to reuse, including when they try to create a new one |
| Delegation | An agent can delegate a whole task to another worktree. You approve a "Delegation request" card; then a visible Claude Code / Codex / Antigravity tab starts there and reports back. Max depth 2, max 4 at once; "always allow" per project |
| Plugins | Drop a `plugin.toml` + script into `~/.gtree/plugins` to give agents a new workflow built on gtree's primitives (`gtree call`). Built-in: `delegate` |
| Handoff | Hand an unfinished task to another agent ("Who should continue?" card, `gtree handoff <agent>`, or MCP `handoff`). The new agent's first message summarizes the goal, progress and current state. Helpers' turns are recorded under the same task |
| Interruptions | Tabs show why an agent stopped — quota used up (with reset time), offline, needs sign-in — instead of looking "done" |
| Notifications and Dock badge | Native notifications when an agent waits for you (not when you're already looking at it); clicking jumps to the session. The Dock badge counts across all projects |
| Teammates | Optional, per project: see what teammates are changing (including uncommitted work) via your team's own git repository, get warned before your agent edits the same lines, and leave each other messages. Signed and encrypted; no account or server; ignored files and AI workspaces are never shared; turning it off withdraws what was shared |

## AI terminal and history

| Feature | What you get |
|---|---|
| Embedded terminal | Real `claude` / `codex` / `agy` in a native GPU terminal (`crates/gpui-term`): IME, selection, scrollback, mouse reporting, ⌘-click links and file paths, image paths open a preview, drag files in to insert paths |
| Find in terminal | ⌘F searches the whole output including scrollback; ↩ / ⇧↩ / ⌘G step through matches |
| Conversation history | ⌘Y lists Claude Code / Codex / Antigravity sessions from any worktree of the repo, with full-text search across all of them, read-only replay and "continue" (resumed in the directory the session started in; switches to the tab if it's already open) |
| AI changes | Per worktree, every agent turn: prompt, reply, changed files and diff; restore a turn's files with confirmation |
| Low resource use | Terminals that aren't visible don't trigger redraws; hidden terminals compress old scrollback (restored losslessly). Idle CPU stays under 1% |

## Files and editor

| Feature | What you get |
|---|---|
| File tree | `git ls-files`-based tree with git status dots and cross-worktree overlap badges; ignored files shown greyed. Directories first, VS Code-style sorting. New / rename (F2) / delete to Trash, drag to move, collapse/expand all |
| Editor | Syntax highlighting (tree-sitter), editing with ⌘S and autosave, protection when an agent changed the file meanwhile. No wrapping by default with correct horizontal scrolling (⌥Z toggles); large files (2–20 MB) open read-only and fast |
| VS Code-style commands | ⌃G go to line, ⌘P with `file:line:col`, ⌘⇧O / `@` symbols, `#` workspace symbols, ⌘/ comments, move/copy/delete lines, folding, ⌘D / ⌘⇧L multi-cursor, find & replace, breadcrumbs |
| Go to definition | ⌘-hover / ⌘-click / F12 for Rust, JS/TS/TSX, Python and Go without a language server; ⌃- / ⌃⇧- to go back and forward |
| Git gutter | Added / changed / deleted markers against HEAD (including unsaved edits); click to see the original and revert the hunk; ⌥F5 / ⇧⌥F5 to jump |
| Images, Markdown, PDF | Images open fit-to-view with zoom and pan; Markdown renders (toggle to source); PDF pages render lazily. Per-file commit history |
| Search | ⌘⇧F across files as you type (`git grep`, respects `.gitignore`), case / whole-word / regex / changed-only / path filters. ⌘P fuzzy file open; `>` for the command palette |

## Git

| Feature | What you get |
|---|---|
| Operations | Push (auto `-u`), force-with-lease, pull / rebase / fetch / merge / cherry-pick / commit / amend / discard / reset / revert, branches and tags (local/remote), worktree add/remove, stash, clone. Context menus by scope; dangerous actions confirmed with a description of the risk |
| Staging | Stage / unstage files, or individual hunks (stage / unstage / discard this hunk), and commit staged changes |
| Create MR | Pushes the branch and opens the "new MR/PR" page for GitHub, Bitbucket or GitLab (including self-hosted) |
| History graph | GPU-drawn commit graph with clear ref labels, search, filters by author / branch / date, expandable commits with diffs, stash drawer. Large repos automatically draw a relevant subset of branches (current, main, AI-active, recent) with manual control. Agent checkpoints appear as their own lanes |
| Compare | Branch-to-branch diff as one continuous scroll (like a PR page), changed-only view with expandable context, tree or flat file list |
| Overlap detection | Finds files changed in more than one worktree (uncommitted or committed), sorted by severity |
| Auto-fetch and watching | Fetches on activation and every 3 minutes; file changes refresh only the affected worktree |
| `gtree worktrees` | JSON of worktrees and branch state (dirty, ahead/behind, pushed, merged incl. squash/rebase) for scripts and agents |

## Agents and integrations

| Feature | What you get |
|---|---|
| Claude Code | Connect from Settings in one click (or `gtree install-claude`): hooks, MCP, collision guard. Coexists with other tools' hooks; individual hooks can be turned off; survives moving the app. See [integrations/claude-code](../integrations/claude-code/README.md) |
| Codex | Same visibility, collision warnings, messages and MCP tools; hooks are pre-trusted |
| Antigravity | Launch, resume, status, per-turn records, collision warnings and messages (delivered before each model call) and MCP tools. "Waiting for your answer" can't be detected, and edits made by shell commands aren't attributed |
| Language for agents | Text gtree sends to agents follows the UI language (Chinese UI → Chinese, otherwise English) |

## iOS simulator for agents

| Feature | What you get |
|---|---|
| Built-in simulator | Agents open a per-worktree iPhone simulator via MCP (`sim_open`, `sim_tap`, `sim_swipe`, `sim_type`, `sim_screenshot`, …), shown live in the right panel. Uses Xcode's simulator; no system permissions, no Simulator.app windows |
| UI by element | `sim_describe_ui`, tap by text / id / role, `sim_wait_visible`, `sim_wait_idle` — no guessing coordinates from screenshots |
| Build and install | `sim_build` builds the worktree's iOS project, installs and launches it; drag a `.app` onto the simulator to install. Device builds / `.ipa` get a clear explanation |
| Logs, crashes, data | `sim_logs`, `sim_crashes` (reason and source lines) and read-only `sim_app_data` (files, UserDefaults, SQLite) |
| Devices | Several device models per worktree; unavailable models explain what's missing (runtime download with progress, or a newer Xcode) |
| Keyboard | Type into the simulator from the Mac keyboard, including IME input and paste |

## Remote control from your phone

| Feature | What you get |
|---|---|
| Connect | LAN, Tailscale and relay can all be on at once; the phone tries them together and prefers direct connections, switching seamlessly. Tailscale is only detected, never launched |
| Pairing and security | New phones must be approved on the computer with a matching 4-digit code; end-to-end encryption only; each phone signs connections with its own key; unused phones expire after 30 days |
| Waiting cards | Answer approval prompts with the exact options shown in the terminal; the computer re-checks the screen before pressing anything. Approve or reject delegation requests |
| Chat view | Claude Code sessions as a chat: replies, tables, code, a collapsed work log, questions and choices; send messages and images, stop, switch permission mode |
| Terminal | View the computer's terminal at its own size (pinch to zoom), or temporarily take it over at phone size |
| Start tasks | Start a new agent task on any worktree from the phone |
| Push notifications | "Waiting for you" pushes, end-to-end encrypted; lock-screen text never includes the command or question |
| Offline-first | Opens instantly with the last known state, then refreshes; explains why a connection fails |
| Languages | English, Japanese and Chinese |

## App

| Feature | What you get |
|---|---|
| Native macOS UI | Transparent title bar, collapsible sidebar, back/forward navigation, light and dark themes with a restrained color scheme |
| Languages | English / 日本語 / 中文, switchable instantly; defaults to the macOS language |
| Onboarding | A short animated tour on first launch; respects "Reduce motion" |
| Settings | Categories (General / Agents / Remote control / Plugins / Teammates / Privacy & data / About) with search |
| Auto-update | One-click update and restart; detects when the app is running from a read-only translocated location and offers to move it to Applications |
| Full uninstall | Removes everything gtree added (only its own hook entries), optionally keeping data, then moves the app to the Trash |
