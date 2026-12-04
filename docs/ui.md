# User interface

> 中文版: [ui.zh-CN.md](ui.zh-CN.md)

gtree's screens: layout, what each part shows, interactions, shortcuts and states. Architecture is in
[architecture.md](architecture.md), feature status in [status.md](status.md).

## Main window

```
┌──────────────────┬───────────────────────────────────────┬─────────────┐
│ ●●●  ▯  ←  →     │ (worktree home: pane tab strips)      │ Files ...  ◨│ ← one row, drags the window
│                  ├───────────────────────────────────────┼─────────────┤
│ ▤ Inbox       2  │                                       │             │
│ ⇄ History        │      Main content (per view)          │ Right panel │
│                  │                                       │ (Files /    │
│ Projects      ＋ │                                       │  Changes /  │
│ ▾ repo A         │                                       │  Search /   │
│    worktree      │                                       │  Simulator) │
│    branch        │                                       │             │
│                  ├───────────────────────────────────────┴─────────────┤
│ ⚙ EN        🔌 3 │ Status bar: branch · changes · conflicts · updated  │
└──────────────────┴─────────────────────────────────────────────────────┘
```

- **Top row**: transparent title bar; traffic lights + hide sidebar / back / forward (back/forward remember repo,
  worktree and view; mouse side buttons work). Empty space drags the window, double-click zooms.
- **Two side columns at most**: sidebar (⌘B) and right panel (⌥⌘B, worktree home and file views only). Right panel
  width 260–720 (drag its edge, double-click = 300); open state and width persist. Toggles always use the
  `panel-left` / `panel-right` icons.
- **Navigation**: **Inbox** (⌘1, all projects, red count of things waiting for you) and **History** (⌘3, whole repo,
  segments *History* / *Compare*). **A worktree's home is its row in the project tree** (⌘2; ⌘4 is an alias): its
  conversation if it has one, otherwise its start page. Left = pick a line, middle = work, right = that line's files
  and changes.
- The Inbox count also appears on the **Dock icon**. When an AI starts waiting for you, gtree posts a native
  notification (click jumps to the session) unless you're already looking at it.
- gtree reopens with the same projects, current project and selected worktrees. While a big repo loads, skeleton
  placeholders and "Reading repository…" replace misleading empty states.
- Icons are lucide SVGs embedded at build time (`assets/icons/lucide/`, `licon("name")`); no emoji.

### Sidebar

- **Projects** (＋: Open Folder… ⌘O / Clone Repository… / Recent; hover × removes from the list, not from disk).
  Plain folders can be opened too ("Not a Git repository"; a button runs `git init` in place). Drag titles to
  reorder; right-click → **Rename** (inline; empty = folder name) / **Restore folder name**. The project title sticks
  to the top while scrolling its worktrees.
- **Worktree row**: name + branch (dim). Click selects; double-click opens the graph; right-click = Git menu:
  Push… (Push / Force Push with lease) · Pull · Pull --rebase · Create Merge Request · Commit (stage all) · Amend Last
  Commit… · Rebase Current Branch… · Switch Branch… · New Branch… · New Worktree… · Discard Uncommitted Changes… · Remove
  Worktree…. Results are toasts (errors persist; click copies output).
  - **With a task** (spinner / bell), clicking opens that conversation from any view — the exact terminal tab that
    raised it, focused so you can answer (sessions in other terminals open as a read-only replay). Otherwise
    clicking opens the line's **start page**.
  - **One row-end marker**: agent status icon if there's a task; else amber △ (same files changed elsewhere) or grey
    "+24 −3" (uncommitted lines).
  - **Status icons**: spinner = working, ringing bell = waiting for you, red × = stopped, the agent's own logo (brand
    color) = open and idle, faint terminal = terminal only. An "awaiting your reply" bell clears once you view that
    tab; permission prompts don't.
  - **Branch line**: latest MR icon (`git-pull-request` open, `git-merge` merged; hover card, click opens browser);
    a running gtree simulator shows "▯ iPhone 16" (teal with the agent's last action for 3 s).
- **Several agents in one line** (`views/agent_rows.rs`): one child row each (status icon + tab name; waiting in
  red); click jumps to that tab. Max 4 rows, else 3 + "n more · k waiting for you" / "Show less". Rows animate with
  `Reveal`.
- **Merged · N** (collapsed): merged lines (by git or merged MR) not in use. **AI temporary workspaces · N**:
  worktrees AI tools create for subtasks (`.claude/worktrees/agent-*`), collapsed.
- **Collapsed projects** still list their in-use worktrees (waiting → running → open), dimmed, as an at-a-glance
  strip; lines with several agents still list their child rows. When the current project is collapsed, the selected
  line shows there too, with its normal selection background. Collapse state is per project, changed only by clicking
  the title, persisted in `collapsed_projects`. One project is expanded at a time.
- **Teammates** (repos with someone else's commits in the last 30 days): share code you haven't handed to the team
  yet and see theirs. **Turn on** expands an inline confirmation (what's synced: uncommitted changes, new files,
  unsent commits; who sees it; what's excluded) → **Start sharing** / **Not now**. Then "You're sharing · Turn off";
  errors in red. Teammates are grouped by person, one row per branch (files · age; "may be out of date" after a day).
  Click opens a read-only compare (main branch → their changes). Syncing is automatic. If a teammate's identity
  changes, nothing from them is shown until you click **It's really them**.
- **Bottom row**: gear + language (`EN` / `日本語` / `中文`) opens Settings (grey "New version" tag when an update is
  ready); `plug` + count opens [Ports](#ports).
- **Floating cards** (release builds, one at a time): *Update* ("Update to vX" + **Update and restart**, **Retry** on
  failure; × only hides it) > *Anonymous usage statistics* (once, **Got it**) > *Move to Applications* (when macOS runs
  a translocated copy; **Move and restart**).

### Toolbar and status bar

- **Toolbar** (History view): current worktree + branch, global **Fetch**. A worktree home has no toolbar; its pane
  tab strips double as the title bar.
- **Status bar**: branch, "Uncommitted changes" / "No changes", fetch state, "Updated 2m ago"; relay and connected
  phones when present. During
  merge/rebase/cherry-pick a red conflict banner with **Abort** (confirmed) / **Continue**. Right side: AIs on this
  worktree open **outside this window** ("1 AI open in iTerm", "another gtree window", "another terminal"); click for
  a session list, pick one to switch to that app or open a replay.

### Menus and shortcuts

- **gtree**: About, Settings… ⌘,, Hide ⌘H, Hide Others ⌥⌘H, Quit ⌘Q (confirms if agents run in embedded terminals).
- **File**: Open Repository… ⌘O, Clone Repository…, New File… / New Folder…, Close ⌘W. **⌘W closes one layer**:
  dialog → overlay → menu → stash drawer → history overlay → replay → current tab (tabs running an AI confirm, with "Don't ask again") → window.
- **View**: ⌘1 / ⌘2 / ⌘3 views, ⌘B sidebar, ⌥⌘B files panel, ⌘[ / ⌘] back / forward, ⌘\ / ⌘⇧\ split right / down, ⌃⌘ + arrows
  (or ⌘⌥ + arrows outside the editor) focus pane, ⌘⇧↩ maximize pane, ⌥Z word wrap.
- **Edit** (file editor): ⌘⌥F find & replace, ⌘⇧F search in files (always cross-file), ⌘/ line comment, ⇧⌥A block
  comment, ⌘D / ⌘⇧L next / all occurrences, ⌥↑↓ move line, ⇧⌥↑↓ copy line, ⌘⇧K delete line, ⌘L select line,
  ⌘↩ / ⌘⇧↩ insert line below / above, ⌥⌘[ / ⌥⌘] fold / unfold, ⌘K ⌘0 / ⌘K ⌘J fold all / unfold all.
- **Go**: ⌘P file, ⌃G line, ⌘⇧O symbol in file, `#` in ⌘P workspace symbol, F12 definition, ⌥F5 / ⇧⌥F5 next /
  previous change, ⌃- / ⌃⇧- back / forward.
- **Worktree home only**: ⌘T new-session picker, ⌘Y history. **Project map**: ⌘= / ⌘- / ⌘0.
- **Window**: Minimize ⌘M, Zoom, Close Window ⌘⇧W (doesn't quit; terminals keep running).
- Rules: every "pick one, then act" overlay is fully keyboard-driven (↑↓, ↩, esc / ⌘W); ⌘W closes the topmost
  layer before anything that ends a process; shortcuts only act where they make sense. Terminals keep `ctrl-p`,
  `ctrl-f`, `tab` and ⌃G for the shell.

### Language and color

- English / 日本語 / 中文 for all UI text, switched instantly. Graph, Diff, AI and worktree stay
  untranslated; git output and logs aren't translated. Text sent to agents is Chinese under the Chinese UI, English
  otherwise.
- **Color has four meanings** (`views/tokens.rs`): red = needs you / blocking; amber = risky; teal = AI working;
  green = git's green (staged, added). Everything else is grey; the accent marks selection only. Solid buttons:
  primary, danger (irreversible), secondary.

## Settings

⌘, / gear. An overlay (~860×600; Esc, click outside or × closes). Left column: search + *General / Agents / Remote
control / Plugins / Teammates / Privacy & data* and *About*; red dots mark categories needing attention; under 700 px
it collapses to icons. Right: one category, settings in cards (name + description, control). Search matches names
and keywords in all three languages; ↩ jumps to the setting and highlights it. ⌘F focuses search; ↑↓ switches
categories; the last category is remembered.

- **General**: Language · Notifications (Allow notifications / On + Send a test / Open System Settings) · "gtree"
  command (Install / Uninstall) · Confirm before closing an AI session · Continue interrupted work after restart ·
  Welcome tour (Replay).
- **Agents**: one *Connect* row each for Claude Code, Codex and Antigravity.
  - Claude Code: Connected / Not connected / Needs repair with **Connect Claude Code** / **Repair** / **Disconnect**;
    **Advanced** shows what's wrong, what's changed, install location, per-hook switches and MCP status.
  - Codex / Antigravity: when installed, Connected / Not connected / Needs reconnecting with **Connect Codex**
    (**Connect Antigravity**) / **Reconnect** / **Disconnect**; when not installed, "Not installed on this machine" +
    **Docs** / **Install**. Only connected agents appear in the new-session menus.
  - *Launch arguments* per agent (e.g. Claude Code `--model opus`, Codex `--model gpt-5-codex`, Antigravity
    `--mode auto`; not for delegated agents).
  - *Don't ask me when delegating*: remembered source → target pairs with **Revoke**.
- **Remote control** ([mobile.md](mobile.md)): pairing requests (verification code, **Deny** / **Allow**); switches for
  **Local network**, **Tailscale**, **Relay server** (any combination); QR code (App / Web page), **New connection
  code**; *Allowed phones* with **Stop push** / **Remove** and "Can start new tasks from this phone".
- **Plugins**: *Viewing files* (Markdown preview, PDF preview) and *Workflows your AI can use* (Built-in / Yours,
  errors in red; **Write one with AI**, **Open plugins folder**).
- **Teammates**: per-project sharing (same state as the sidebar); *Team plan* (in development) with **Contact us**.
- **Privacy & data**: Anonymous usage statistics · Where your data lives (`~/.gtree`) · *Danger zone*:
  **Remove gtree…** expands an inline list of what will be removed + "Keep collaboration records and timeline
  checkpoints" (off by default) + **Remove and quit**.
- **About**: version; release builds add an update row: **Update and restart** when an update exists, otherwise
  **Check for updates** (**Move and restart** when macOS runs a translocated copy).

## Onboarding

Shown once to new users: a card over a blurred snapshot of the window, six pages — *Welcome to gtree*, *See who
needs you, at a glance*, *No more collisions*, *Undo any turn*, *Every project on one map*, *Last step: connect Claude
Code*.

```
┌──────────── main window (frozen blurred snapshot + dim) ─────────────┐
│        ╭──────────────── 640 ────────────────╮                       │
│        │  ╭──────── clip 600 × 336 ────────╮ │                       │
│        │  ╰────────────────────────────────╯ │                       │
│        │   Title (20pt)                      │                       │
│        │   Body (13pt, fixed three lines)    │                       │
│        │   ● ━ ● ● ● ●      Skip  Back [Next]│                       │
│        ╰─────────────────────────────────────╯                       │
└──────────────────────────────────────────────────────────────────────┘
```

- Each page: a looping text-free animation + title + one sentence. Last page: **Later / Back / Connect and start**
  (or **Get started** if connected). Hidden buttons leave their slot empty.
- → / ↩ next, ← back, Esc / ⌘W close; clicking outside does not close. Damped animations; *Reduce motion* uses
  fades and still frames. Falls back to a solid backdrop when the snapshot is unusable.
- Existing users never get it automatically (replay from Settings). Sidebar cards wait until it's closed.

## Welcome page and cloning

No open projects: **Open Folder…**, **Clone Repository…**, recent list (≤8, `~/.gtree/recent.json`). Clone: URL (https
/ ssh, system credentials) → parent folder → background clone with a progress banner → opens when done.

## Start page

A line with no open session shows this (`views/start_page.rs`): what state the line is in and what to do next.

```
                    [gtree logo]
                  feat/login-oauth
                     gtree-login
  ┌──────────────────────────────────────────────────────────────────────┐
  │ ⑂ This branch has been merged    [Delete worktree] [Start a new branch] │
  │ △ 2 files are also being changed elsewhere                [See which] │
  │ ✎ 3 files not committed · +24 −3                       [View changes] │
  │ ⇣ 4 new commits on the remote                                 [Pull] │
  │ ⇡ 2 commits not pushed                                        [Push] │
  │ ⑂ MR !4198 · Not merged                                    [Open MR] │
  │ ⑂ No MR yet                                              [Create MR] │
  │ ⇣ 12 commits behind main                          [Rebase onto main] │
  └──────────────────────────────────────────────────────────────────────┘
   [New Claude Code session ▾] [Open terminal] [Open a file]
   New session ⌘T · History ⌘Y · Show / hide files ⌥⌘B · Changes ⌃⇧G
```

- Only true facts, each with its action, ordered: merged → overlap, uncommitted → pull, push → MR → behind main.
- MR state comes from the platform via local `glab` / `gh` (`gtree_core::mr`); a merged MR counts as merged even after
  a squash ("Merged via MR !4101"). "No MR yet" and "behind main" are computed in the background; until then
  "Checking this worktree…" (never a premature "up to date"). Neither shows for the main worktree.
- Diverged after a rebase: one amber line "Rebased: differs from the remote copy of this branch" + **Push (overwrite
  remote)** (`--force-with-lease`, confirmed). **Rebase onto main** is disabled with uncommitted changes.
- Nothing pending: "Up to date — nothing to do here".
- **See which** expands the overlapping-file list in place: only files where at least one side is uncommitted, both
  uncommitted (red) before one committed (amber); AI temporary worktrees are ignored. Each row has **Compare**.
  **View changes** opens the line's diff in the main area; **Open a file** switches the right panel to Files and opens ⌘P.
- **New … session** is a split button: the left half starts the agent you used last; ▾ lists Claude Code plus Codex /
  Antigravity if connected in Settings, then **Manage agents…** (Settings › Agents). A plain folder shows only "Not a Git
  repository…" + **Create Git repository**.

## Worktree home: AI terminals

Embedded terminals (`crates/gpui-term`) run the real `claude`, `codex` and `agy` — their own UI, unchanged.

```
┌ (🤖 fix login ×)  ⟳ write tests  ＋                   [🕘 History] [↺ Restart] ┐
│ ▐▛███▜▌  Claude Code v2.1                                                   │
│ ❯ Try "refactor root.rs"                                                    │
└─────────────────────────────────────────────────────────────────────────────┘
```

- **Never auto-started**: ⌘T or a start-page button starts a session. The shell runs with `-lic` (your normal PATH);
  when the agent exits you stay in the shell.
- **Tabs** in the title bar: status icon + topic from the terminal title (Codex and Antigravity don't set one: latest
  prompt, else the resumed session's title). ＋ / ⌘T opens a picker: New Claude Code session, New Codex / Antigravity
  session if connected, Open terminal, Manage agents…; first item highlighted. **Restart** starts a new
  session in the tab; when the shell exits: "Terminal exited" + **Reopen**.
- Each worktree has its own terminals; others keep running in the background. Colors follow gtree's theme.
- **⌘-hover / ⌘-click** opens URLs, OSC 8 links and existing `path:line` references (hard-wrapped URLs are joined).
  Image paths and Claude Code's "[Image #N]" show a preview on ⌘-hover and a large view on ⌘-click.
- **⌘F** finds in the terminal (including scrollback; full-screen apps only expose the current screen); ↩ / ⇧↩
  previous / next.
- macOS editing keys: ⌘←/→, ⌘⌫, ⌥←/→. Files dropped from Finder type escaped paths; dragging from the file tree into
  the middle of a terminal pane inserts the path at the cursor ("Insert path").
- **Phone size**: when a phone takes over the size ([mobile.md](mobile.md)), the terminal draws centered at the phone's
  size with the bar "Your phone is using this terminal · Click here to take it back"; clicking, typing or switching to
  it takes it back.

### Split panes

Up to 4 panes, each with its own tab strip (`views/panes.rs`).

```
┌ (▣ Terminal ×) ＋        ↺ ◫ ⤢ × [🕘 History] │ (</> main.rs ×) ＋     History ▭ ◫ ⤢ × ┐
│ repo $ cargo test …                          │ 1  // main entry                       │
├ (▣ Terminal ×) ＋                  ↺ ◫ ⤢ × ──┤ 2  fn step_0(x: u32) -> u32 { … }      │
│ repo $ █                                     │                                        │
└──────────────────────────────────────────────┴────────────────────────────────────────┘
  ↺ Restart  ◫ Split Right  ⤢ Maximize Pane  × Close Pane
```

- Terminals, files, uncommitted changes and AI turns mix as tabs; all pane headers align, top ones double as title bar.
- **Opening** a document reuses an existing tab, else adds to the focused (or last used) document pane, else splits
  right. The same file can be open in two panes (shared buffer).
- **Drag** a tab or a file: pane edge = split there, middle = join ("Move here"), tab strip = insert. Max 4 panes.
- **Dividers** drag to resize (min 240×120), double-click = 50/50. Focused pane has the content-colored tab strip.
- ⌘\ / ⌘⇧\ split (a file tab duplicates the file), ⌃⌘ + arrows focus, ⌘⇧↩ maximize, ⌘W closes the tab (unsaved files
  ask **Save / Don't Save / Cancel**). Tab menu: Split Right / Split Down / Move to Other Pane / Maximize Pane / Close /
  Close Other Files / Close All Files (never batch-closes terminals).
- Terminal tabs show per-session status icons. Closing a pane moves its terminals to a neighbour.
- File panes: amber dot = unsaved; Save, View changes, Preview/Source, History, Open in New Window (narrow panes keep
  only Save and preview, the rest in "…"). Tabs are 120–220 px and the strip scrolls. **Open in New Window** edits the
  same buffer in its own window.
- **Persisted per worktree** (`~/.gtree/layouts.json`). Terminals open at quit reopen in place
  (`views/session_restore.rs`): agents resume in their start directory; working ones are asked to carry on; ones that
  were forced to stop show "This was in the middle of something before the restart. Carry on? Continue · Dismiss".
- History, Compare and Inbox stay full-page.

### Conversation history (⌘Y)

A quick-pick at the top of the AI area (640 wide, ≤10 rows); dims only the AI area. esc / ⌘W / ⌘Y closes.

```
┌ 🔍 Search conversations…                               [⑂ This worktree] ┐
│ All 42   Claude Code 30   Codex 9   Antigravity 3                        │
├──────────────────────────────────────────────────────────────────────────┤
│ Today                                                                    │
│ Leftover background processes after quit       Open elsewhere  just now │
│▌Hide stats button                              [View only]       6h ago │ ← highlighted
│ Yesterday                                                                │
│ Unify sidebar icon style                                         1d ago │
├──────────────────────────────────────────────────────────────────────────┤
│                                              ↩ Continue · ⌘↩ View only │
└──────────────────────────────────────────────────────────────────────────┘
```

- Rows: title + branch (if different), **Open** / **Open elsewhere** / **Background** / **Running in background**, age;
  sections Today / Yesterday / Previous 7 days / Older. **This worktree** (⌘E) filters; agent chips *All / Claude
  Code / Codex / Antigravity* (with session counts) filter by agent.
- **↩ continue** (switches to the tab if already open), **⌘↩ view only**; click = ↩. Searching (prompts + replies,
  all words must match) shows one row per session with a snippet.
- **View only** replays the conversation read-only in Claude Code's style (`❯`, `⏺`, `⎿`, diffs); from search it has a
  find bar ("hono · 2 / 13 · ↑ ↓").
- **Continue this session** opens a new tab in the session's start directory running `claude <args> --resume <id>`
  (Codex: `codex resume <id>`; Antigravity: `agy --conversation <id>`). Shows **Read-only** instead when the session
  is open outside gtree, still running headless, or its directory is gone.

## Right panel

Tabs **Files** (⇧⌘E) / **Changes** (⌃⇧G, with count) / **Search** (⇧⌘F) / **Simulator** (iOS). Selected tab is
underlined; the last one is remembered. If tabs don't fit they scroll while the buttons stay fixed.

### Changes

- **Uncommitted N** (top, ≤55% height; "Clean" when clean): staged / unstaged / untracked / conflicted; **Stage all /
  Unstage all**, **Discard all** in "⋯". Clicking a file opens its diff; +/− stage. Commit box (1–4 lines) +
  **Commit staged (N)**.
- **AI turns** (bottom; collapsible heading): see [AI turns](#ai-turns).
- **Hunks**: diffs show *Staged* and *Unstaged* separately; hovering a hunk header offers **Stage hunk** / **Discard
  hunk** (confirmed) / **Unstage hunk**; the view refreshes in place. If the file changed meanwhile: "Refreshed — try
  again". Binary, symlinks and conflicts are staged whole.

### Files

- Dots: yellow unstaged, green staged, grey untracked, red conflict, ⚠ overlap; folders show their most important
  descendant. Files opened elsewhere are revealed in the tree.
- **Collapse All Folders / Expand All Folders**, **New File… / New Folder…** (inline input; `a/b/c.ts` creates folders;
  invalid names get a red message). With the tree focused, **F2 / ↩** renames the selected row.
- **Delete** moves to the Trash after confirmation (else offers **Delete Permanently**). Drag a file onto a folder to
  move it.
- Context menu: New File… / New Folder… · Open in New Window / Open in Browser (.html) / Open with Default App / Reveal
  in Finder / Open in Terminal · Copy Path / Copy Relative Path · Rename… / Delete.

### Search (⌘⇧F)

```
┌──────────────────────────────────────┐
│ 🔍 workspace            Aa  ab  .*   │
│ 📁 Files: *.rs  !tests      Changed  │
├──────────────────────────────────────┤
│ ⌄ 📄 Cargo.toml  crates/gpui-term ● 2│
│      9  gpui = { workspace = true }  │ ← matches highlighted
│ › 📄 Cargo.toml  crates/gtree-ai    7│
├──────────────────────────────────────┤
│ 338 matches · 50 files · in gtree    │
└──────────────────────────────────────┘
```

- Opens with the last query selected; searches as you type (`git grep`, 250 ms). Results group by file; clicking a hit
  opens it with the line selected and keeps the results. ⌘G / ⌘⇧G step through hits; esc returns focus.
- **Aa** case, **ab** whole word, **.*** regex (`git grep -P`, else `-E`; errors show "Invalid regular expression: …"),
  **Changed** = only uncommitted files; Files box takes globs, `!` excludes. Over 500 hits are truncated. No replace.

### Simulator (iOS)

Shown when Xcode is installed and the worktree is an iOS project (or already has a gtree device).

- Empty: **Open iPhone Simulator** (each worktree gets its own devices, separate from Xcode's). Running: device button,
  Home, Shut down, framed screen; mouse = touch; a teal "AI is using it · …" strip after agent actions. Agent calls
  (`sim_open`, `sim_build`, …) from the selected worktree switch the panel here.
- Click the screen to type into it ("Typing goes to the simulator · ⌘V pastes"); IME text goes via paste.
- Drop a simulator `.app` to install and launch it; other packages are rejected with an explanation.
- Device picker: this worktree's devices, New iPhone / New iPad, keyboard-driven; *Needs an update to use* lists
  devices that need a newer Xcode or runtime, with **Download iOS runtime** / **Open Xcode in the App Store**.

## History (commit graph)

- GPU-drawn graph: commit dots (HEAD hollow), lane colors from `tokens::lane`, Bézier merges. At most 14 lanes; with
  more branches gtree **picks automatically** (current → main → worktree branches with working AIs → other worktrees →
  recently active). Filter button: "Filter · 189/964 branches" / "Filter · 8 branches selected" / "Filter · All
  branches"; dropdown **Pick automatically** / **Show all branches**, sections *On the graph* / *Not shown*.
- Ref labels: `git-branch` local, `cloud` remote, `tag` tag; synced local + origin merge into one.
- **Ref menu**: Switch to This Branch, Merge into Current Branch, rebase onto it, Push This Branch, Create Merge
  Request, Delete Local / Remote / Local + Remote; tag push / delete.
- **Commit menu**: Copy Commit Hash, Create Branch Here…, Add Tag Here…, Cherry-pick, Revert This Commit, Rebase
  Current Branch onto This, Reset to Here… (destructive ones confirmed).
- Toolbar: search (⌘F) with match navigation, **Filter** (author / branch / time), toggles **Tags**, **AI turns**,
  **Merged branches**, **Stash · N** (stash drawer: stash / Apply / Pop / Drop).
- Infinite scroll for older commits. Clicking a commit opens a drawer with its files (Tree / List) and diffs.
- **AI turns** toggle draws each Claude turn checkpoint of the last 3 days (`refs/gtree/agent/<session>`) as teal
  commits from HEAD, titled with the prompt.

## Compare

- **From / To**, each picked worktree → branch; default main branch → current worktree.
- Collapsible file list (Tree / List, filter) and one long scroll of all files, PR-style; each file header has
  **Changes only** / **Full file**. Folded context: "⋯ N unchanged lines". Character selection + **Copy selection ⌘C**.
  Long lines scroll horizontally with line numbers pinned.
- The same view renders uncommitted changes and AI turn details.

## AI turns

Each agent turn in the worktree (recorded by the Stop hook, kept 30 days): see what changed, roll back if needed.
The list is in the Changes tab; clicking a turn opens its detail in the main area.

```
┌ AI turns  25                    ⋯ ┬ Move greeting logic into greet module   [↺ Restore to this turn] ┐
│ Add usage to README      2m ago   │ 🤖 Split out src/greet.rs; main only parses arguments.            │
│ 1 file · README.md                │ 5m ago · main                                                     │
│ Move greeting logic in…  5m ago   ├───────────────────┬───────────────────────────────────────────────┤
│ 3 files · greet.rs and more       │ file list         │ diff (same as Compare)                        │
└───────────────────────────────────┴───────────────────┴───────────────────────────────────────────────┘
```

- Only turns that changed files are listed ("⋯" → **Show N turns without file changes**, **Legacy snapshots**). A
  divider separates sessions.
- Detail: prompt, last reply (**Show all / Show less**), time / branch, and the turn's changes vs the previous
  checkpoint.
- **Restore to this turn** → "Click again to restore": rewrites only the files that turn touched; index and branches
  are untouched.

## Inbox

Cross-project; answers **is anything waiting for me?** Design in [agent-network.md](agent-network.md).

```
┌ Inbox ──────────────────────────────────────────────────────────────┐
│  2 things are waiting for you                                       │
│ ┃🔔 web / feat-oauth: finished, awaiting your reply        12m ago┃ │ ← red tint, row clickable
│  Worth a look                                                       │
│   ⏱ api / api hasn't done anything for 25 min               [✓]     │
│   💬 The AI in web / main answered your question                    │
│  Working now                                                        │
│   ⟳ web / web  add restore button to timeline                       │
│      └ Asking api / api: which fields does login return            │
│  ▸ Project map                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

- Whole rows click through to the session; secondary actions (Got it / Compare / Hand to my AI) appear on hover.
  ↑↓ / ↩ / ⌫ work.
- **Waiting / stopped / teammate collisions and messages**: red, counted in the badge.
- **Forced to stop** (Claude Code `StopFailure`, `views/stopped.rs`): Out of usage · back at 5:00 AM, Connection
  dropped mid-way, Sign-in expired, Account unavailable for now, Conversation too long, Error on their end. Offline and
  pending usage resets are amber and uncounted until the reset time passes. Also shown on the terminal tab, sidebar,
  a bar under the terminal (with what to do and **Who should continue?**), desktop notifications and the phone.
  Cleared when you talk to the agent again or the session ends.
- **Worth a look** (uncounted, dismissible): uncommitted overlaps between lines, a "working" agent silent for 10+ min,
  an AI waiting on another AI, answers to your questions, undelivered messages to live sessions.
- **Working now**: AI-to-AI traffic hangs under each row.
- Empty: "Can't see what your AIs are doing yet" + **Connect Claude Code**, or "All good".
- **Project map**: project cards (worktrees with status, branch or current activity, changes ↑ ↓); dependency arrows
  (dashed when declared) and teal lines for live AI conversations. Pans and zooms like a map (pinch / ⌘ + scroll /
  drag / double-click to fit, ⌘= ⌘- ⌘0). Hover a worktree → **Start here**: ↩ new session, ⌘↩ ask its agent (a
  background fork answers). Rows with a session offer **Take a look**.

### Who should continue? (handoff)

`views/handoff_card.rs`; concept in [handoff.md](handoff.md). Opened from the stop bar, a tab's context menu, MCP
`handoff` or `gtree handoff <agent>`.

- Card under the terminal: work in hand ("N steps left · N uncommitted files · Stopped at: …"), candidate agents
  ("Ready", "85% of usage used", "Not signed in"), and an option to wait for the original. Recommended one preselected
  (Requested / Last choice). "Don't ask again for this project" checkbox.
- **Continue with Codex** (or **Stop Claude Code, continue with Codex**). "↩ Confirm · 1–2 Choose · Esc Not now".
- Afterwards a new tab "codex 2 · Took over"; the original shows "Handed to Codex". When the original is back:
  **Hand back to Claude Code** / **Keep Codex**.

## Delegation requests

When an agent wants to start an agent in another line, send text to a tab, or asks for confirmation, a card appears
bottom-right:

```
┌ 🤖 Delegation request                        1 more ┐
│ The agent in gtree / main wants to start Claude    │
│ Code in gtree / feature to do this:                │
│ ┌────────────────────────────────────────────────┐ │
│ │ the exact task text (monospace, scrolls)       │ │
│ └────────────────────────────────────────────────┘ │
│ [Don't ask again]       [Decline] [Approve & start] │
│                          ⌘↩ approve · ⌘. decline   │
└────────────────────────────────────────────────────┘
```

- One card at a time. ⌘↩ / ⌘. only work after the card has been shown for 1 s. Declining tells the agent to ask you.
- **Don't ask again** remembers the source → target project pair (revocable in Settings → Agents). Unverified senders
  get an amber warning and no *Don't ask again*.
- Approved tabs open in the target line without switching your view; the Inbox shows "Delegated by / to" lines.

## Quick open (⌘P) and command palette (⌘⇧P)

```
        ┌──────────────────────────────────────────┐
        │ 🔍 ass                             6/143 │
        ├──────────────────────────────────────────┤
        │ claude_sessions.rs  crates/gtree-core/src│ ← highlighted
        │ transcript.rs       crates/gtree-core/src│
        ├──────────────────────────────────────────┤
        │ ↑↓ select   ↩ open   esc close           │
        └──────────────────────────────────────────┘
```

- Recently opened files first (cursor on the second = previous file). `foo.rs:42:5` opens at line/column.
- Prefixes: `:` line (⌃G), `@` symbol in file (⌘⇧O), `#` workspace symbol, `>` command. `:` and `@` preview while
  moving; esc restores the previous position.
- **⌘⇧P** = the same overlay with `> `: commands with shortcuts; commands that can't run now aren't listed.

## Opening from outside

- `gtree .` / `gtree src/main.rs:20:5` (or Finder "Open With", or ⌘-click in a terminal) brings gtree forward,
  switches to the project and worktree and opens the file at that position. Files outside repos open in a file
  window; missing paths show "Not found: …".
- The "gtree" command is installed automatically on first launch of release builds; Settings → General manages it.

## Files

Files open as tabs in document panes. The editor is gpui-component's code editor.

- Code doesn't wrap by default (⌥Z per tab); horizontal scroll reaches the widest line. Markdown source wraps.
- **⌘S** saves (unsaved = amber dot); closing an unsaved file asks. If the file changed on disk: **Reload (discard my
  edits)** / **Overwrite anyway**. Non-UTF-8 files are read-only.
- ⌘F find, ⌘G / ⌘⇧G next / previous, ⌘⌥F replace, ⌘/ comment, ⌘D / ⌘⇧L multi-select.
- **Large files** (2–20 MB) open read-only with highlighting and extras off; binary / >20 MB files show the reason.
- **Images**: fit to pane, zoom controls in the header ("1000 × 3000 · 21%"), ⌘0 / ⌘1 / ⌘= / ⌘- when focused,
  pinch, double-click toggles fit ↔ 100% (`views/image_view.rs`). SVG has a source toggle.
- **History**: side list of commits touching the file; click opens that commit's diff.
- **Breadcrumbs** `src › views › file.rs › RootView › render`: path segments reveal in the tree, symbols open ⌘⇧O.
- **Go to definition** (Rust / JS / TS / TSX / Python / Go): ⌘-hover / ⌘-click / F12; ambiguous names show a picker;
  ⌃- / ⌃⇧- back / forward.
- **Change bars** vs HEAD (green added, amber modified, red deleted, including unsaved edits); ⌥F5 / ⇧⌥F5 jump;
  click a bar for "Before (in HEAD)" + **Revert This Change**.
- **Markdown** and **PDF** (plugins, on by default) render previews; Markdown has a Source / Preview toggle.

## Ports

- Entry at the right of the settings row: `plug` + number of open ports in your projects (grey dot = some unused,
  amber = unused and reachable on your network).
- Panel (400 wide): groups per project → Outside your projects → Other apps (view only). Rows:
  `:port program · worktree`, why and how long; click opens in the browser.
- States: In use by AI / In “tab” (**Show terminal**) / In another terminal / Its terminal was closed / Its worktree
  was removed. **Stop** stops unused ports directly and asks for the rest; **Stop unused (N)** stops all unused ones.
  See `views/ports.rs`, `gtree_core::ports`.
