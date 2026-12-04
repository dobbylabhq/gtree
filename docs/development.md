# Development

> 中文版: [development.zh-CN.md](development.zh-CN.md)

## Prerequisites

```bash
# 1. Rust (we develop on nightly; stable is untested)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup default nightly

# 2. macOS: Xcode Command Line Tools
xcode-select --install

# 3. Linux
sudo apt install libvulkan-dev libxcb-xfixes0-dev pkg-config

# Windows: Visual Studio Build Tools 2022

# 4. AI tab: the CLI of each agent you use — Claude Code (`claude`), Codex (`codex`), Antigravity (`agy`).
#    gtree starts them through your shell with `-lic` (login + interactive), so if the command works in your
#    terminal it works in gtree — PATH comes from .zprofile / .zshrc, even when gtree is launched from Finder / Dock.
```

If your `cargo` defaults to the Cranelift backend for local crates, build with `CARGO_DEV_CRANELIFT=0`
(`vendor/gpui-base` uses `__mod_init_func` link sections that Cranelift doesn't support).

## Build and run

```bash
# Run against a repository (recommended)
cargo run -p gtree-ui -- --repo /path/to/your/git/repo
# Run, detecting the repository from the current directory
cargo run -p gtree-ui
cargo run -p gtree-ui -- --repo . --tab ai   # open a view directly: ai / graph / diff / network
                                             # (omit to return to the last one)

# Tests
cargo test -p gtree-core    # core logic, no UI, fastest
cargo test                  # everything

# Release build
cargo build --release -p gtree-ui

# macOS app bundle: target/gtree.app ("gtree Dev", bundle id com.dobbylab.gtree.dev)
# Runs scripts/build-mobile-web.sh first and copies the phone web page into Contents/Resources/mobile-web
# (needs nsh and Homebrew's llvm; fails early if either is missing)
scripts/bundle-macos.sh [release|debug] && open target/gtree.app
```

- `bundle-macos.sh` signs the whole bundle ad hoc and verifies with `codesign --verify --strict`. The variables `GTREE_APP`,
  `GTREE_APP_NAME` and `GTREE_BUNDLE_ID` override the output path, display name and bundle id.
- Official releases use bundle id `com.dobbylab.gtree`; the dev bundle uses `com.dobbylab.gtree.dev`, so both can run side by side.
  They share `~/.gtree/` (recent repositories, settings, ledger).
- **Builds from source do not auto-update.** Only the official release bundle checks for updates.
- The build commit is in `CFBundleVersion` (`-dirty` if the work tree had changes):
  `defaults read target/gtree.app/Contents/Info.plist CFBundleVersion`.
- The agent integrations (Claude Code, Codex, Antigravity; installed from Settings or `gtree install-claude` /
  `install-codex` / `install-antigravity`) call a fixed entry point, `~/.gtree/bin/gtree`, which forwards to the real binary. The official release re-points it to itself on every launch; dev builds
  don't. To route hooks to your own build temporarily, click "Reinstall" in its settings (or run
  `target/release/gtree install-claude`); it stays until the official release starts again.

## Opening from a terminal (like `code`)

```bash
gtree .                         # open the project containing this folder and switch to its worktree
gtree src/main.rs:20:5          # open a file with the cursor at line 20, column 5 (`:col` optional)
gtree -g src/main.rs:20         # `code -g` compatible form
gtree a.rs b.rs ../other-repo   # several at once
```

- If gtree is already running, the request goes through the single-instance socket (`~/.gtree/gui.sock`; dev bundles and
  `cargo run` use `gui-dev.sock`). The command returns 0 immediately, no second window opens; gtree switches to that project /
  worktree, opens the file and comes to the front.
- If not running, a `.app` is launched with `open -a`; a bare binary starts a detached process and the request is handed over
  once its socket is ready (up to 30 s).
- Relative paths resolve against the shell's directory; a missing path is an error (exit 1). A file whose name really ends in
  `:<number>` is treated as a file name.
- Folders outside any git repository still open as projects; a **file** outside a repository opens in a separate file window.
- Unix socket paths are limited to ~104 bytes; when the path would be too long gtree falls back to
  `/tmp/gtree-<uid>/<short HOME hash>-…sock`.

**PATH.** gtree's embedded terminals put `~/.gtree/bin` first on PATH and set `GTREE_SOCK` to the current instance. For the
system terminal, `gtree install-cli` (or Settings → General → gtree command, or ⌘⇧P "Install gtree command in PATH"):

- **Where**: the first of `/opt/homebrew/bin` → `/usr/local/bin` → `~/.local/bin` → `~/bin` that is on your login shell's PATH
  (read via `$SHELL -l -c /usr/bin/env`, 3 s timeout), has no existing `gtree`, and is writable — it creates a symlink
  `gtree → ~/.gtree/bin/gtree`. No sudo, never overwrites someone else's file.
- Otherwise it appends one PATH line marked `# added by gtree: gtree command` to your login shell config: zsh `~/.zprofile`;
  bash the first existing of `~/.bash_profile` / `~/.bash_login` / `~/.profile` (creates `~/.bash_profile` only if none exist);
  fish `~/.config/fish/conf.d/gtree.fish`.
- `gtree install-cli --auto` installs only once (recorded as `cli_auto_installed` in `~/.gtree/settings.json`) and never
  reinstalls after a manual uninstall. Dev builds, `cargo run`, `--snapshot`, `GTREE_DEBUG_*` and `dev.sh` never auto-install.
- `gtree uninstall-cli` removes only symlinks that point to `~/.gtree/bin/gtree` and only the marked lines.
- Testing: `GTREE_CLI_BIN_DIR=<temp dir>` replaces the candidate directories with one (treated as on PATH) — **don't write to
  system directories on a real machine**; `GTREE_CLI_AUTO_TEST=1` makes a debug build run the first-launch auto-install:
  `env -i HOME=<temp> PATH=/usr/bin:/bin SHELL=/bin/zsh GTREE_CLI_AUTO_TEST=1 GTREE_CLI_BIN_DIR=<temp>/bin target/debug/gtree --snapshot x.png --snapshot-delay 3`.

**Finder.** "Open With → gtree" on folders / text files, dropping on the Dock icon and `open -a gtree <path>` use the same entry
(only for a `.app`; `LSHandlerRank = Alternate`, so it never becomes the default app).

Debug / screenshot instances (`dev.sh`, `--snapshot`, `GTREE_DEBUG_*`) don't listen on the socket and don't come to the front
on requests. Set `GTREE_LISTEN=1` to force listening when testing; keep the temporary HOME short
(`mktemp -d "$TMPDIR/gth.XXXX"`).

## Sub-commands

```bash
gtree --help                                          # list
gtree <path>[:line[:col]] …                           # open in gtree (see above)
gtree worktrees [--repo <path>]                       # worktrees + branch status as JSON
gtree claude-sessions [--repo <path>] [--search <q>]  # this repository's Claude Code sessions / search them, JSON
gtree snapshot --repo <path> --label "<summary>"      # (legacy) record a snapshot; superseded by timeline checkpoints
gtree agent-event                                     # read an agent hook event from stdin (called by hooks)
gtree install-claude [--dir <path>] [--no-mcp]        # install the Claude Code integration (hooks + MCP + session context);
                                                      # Settings → Agents is easier
gtree uninstall-claude [--no-mcp]                     # remove gtree's hook entries (incl. old locations), scripts, MCP
gtree install-codex | uninstall-codex [--no-mcp]      # same for Codex (~/.codex/hooks.json, marked trusted)
gtree install-antigravity | uninstall-antigravity [--no-mcp]   # same for Antigravity (agy)
gtree install-agent | uninstall-agent <claude|codex|antigravity> [--no-mcp]   # generic form of the above
gtree install-cli [--auto]                            # put `gtree` on the system terminal's PATH
gtree uninstall-cli                                   # remove it
gtree deps [--json]                                   # dependencies between registered projects (re-detected first)
gtree deps add <project> <depends-on> [note]          # declare a dependency manifests can't show (e.g. site → backend API)
gtree deps rm <project> <depends-on>                  # remove a declared dependency
gtree mcp                                             # MCP server for agents (stdio); registered by the install-* commands
gtree call <tool> key=value …                         # call one of gtree's agent tools from the command line
gtree handoff <agent> [--note "…"] [--task <id>] [--force]   # continue this worktree's task with another agent (handoff.md)
gtree session-context                                 # SessionStart hook: reads payload on stdin, prints additionalContext
gtree edit-guard                                      # PreToolUse / PostToolUse / Stop hook: same-file edit warnings
```

`<agent>` for `handoff` is `claude`, `codex` or `antigravity`.

The hook sub-commands (`agent-event`, `edit-guard`, `session-context`) always exit 0 and print a valid "pass" response for that
agent and event, whatever the input (garbage JSON, non-git directory, empty stdin).

When testing `gtree call`, `gtree handoff` or MCP from inside Claude Code or a gtree terminal, start with `env -i …`: inherited
`GTREE_SOCK`, `CLAUDE_CODE_SESSION_ID` and `GTREE_TAB` would connect the test to your running gtree and your own session.
Integer arguments to `gtree call` arrive as floats (`id=3` → `3.0`).

### Agent network (`gtree mcp` / `gtree deps`)

Design: [agent-network.md](agent-network.md). Data lives in the local ledger `~/.gtree/gtree.db` (SQLite).

```bash
# Try the MCP server by hand (one JSON-RPC message per line):
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"who_is_working","arguments":{}}}' | gtree mcp
```

**Simulator tools (`sim_*`)** need Xcode and at least one iOS runtime (`xcodebuild -downloadPlatform iOS`); without them the tools
don't appear. Use a scratch repository. Devices are created per worktree, named `gtree · …`, in gtree's own device set
`<GTREE_SIM_DIR>/devices` (default `~/.gtree/sim/devices`) — invisible to plain `xcrun simctl list`; use
`xcrun simctl --set ~/.gtree/sim/devices list devices`.

- Clean up: `xcrun simctl --set <dir> delete all` (only on that dir) and delete `<GTREE_SIM_DIR>/*.json`; the `sim_build` cache is
  `~/Library/Caches/gtree/build/`.
- App stdout / stderr (what `sim_logs` reads) is `<GTREE_SIM_DIR>/logs/<udid>/<bundle id>.log` (previous launch `.prev.log`), only
  for apps launched through gtree. If `GTREE_SIM_DIR` is under `/tmp`, the simulator writes it to `<device set>/<udid>/data/tmp/…`.
- `sim_crashes` reads `~/Library/Logs/DiagnosticReports/*.ips` (read-only).
- Frame rate: `cargo run --release -p gtree-sim --example seed_rate <udid>`.
- Don't actually download runtimes when testing the "download iOS runtime" flow: `GTREE_SIM_DOWNLOAD_CMD="<script>"` substitutes a
  script printing fake progress (`…: 45.2% …`, `\r`-refreshed); debug builds accept `GTREE_DEBUG_SIM_RUNTIMES=<json>` in place of
  `simctl list runtimes -j`.
- Debug builds simulate a drag-and-drop install with `GTREE_DEBUG_DROP="<sec>,<x>,<y>,<hold ms>;<file>"` (logical coordinates,
  1280×800 window).

| Variable | Effect |
|---|---|
| `GTREE_DB` | Ledger path (default `~/.gtree/gtree.db`); point tests / screenshots at a copy |
| `GTREE_ASK_MODEL` | Model used by the "ask" fork (default: same as the target session; e.g. `haiku` to save cost) |
| `GTREE_CLAUDE_BIN` | Path to `claude` used for "ask" forks (when launched without your shell PATH) |
| `GTREE_CODEX_BIN` / `GTREE_AGY_BIN` | Path to `codex` / `agy`, checked before PATH |
| `GTREE_AGY_CONFIG_DIR` | Antigravity config directory (default `~/.gemini/config`); point tests at a temp dir |
| `GTREE_SIM_DIR` | Simulator registry (default `~/.gtree/sim`), device set in `devices/`; MCP process and UI must agree |
| `GTREE_SIM_BUILD_DIR` | `sim_build` cache root (default `~/Library/Caches/gtree/build`) |
| `GTREE_CRASH_DIR` | Where `sim_crashes` reads crash reports (default `~/Library/Logs/DiagnosticReports`) |
| `GTREE_FORK` | Set by gtree on "ask" forks (can't ask others; their hook events are ignored). Don't set by hand |
| `GTREE_OPEN_SETTINGS` | Open Settings at launch: `general` / `agent` (old name `claude`) / `remote` / `plugins` / `team` / `privacy` / `about`; `uninstall` expands the delete confirmation; `search:<term>` pre-fills search |
| `GTREE_WINDOW_SIZE` | `<w>x<h>` initial main window size (default 1280×800) |
| `GTREE_LANG` | UI language (`en` / `ja` / `zh`) |

Screenshot anything related to the agent integrations with a **temporary HOME**; never install / uninstall against your real
`~/.claude`, `~/.codex` or `~/.gemini`:

```bash
H=$(mktemp -d); mkdir -p $H/.claude
HOME=$H GTREE_LANG=en GTREE_OPEN_SETTINGS=agent gtree --repo . --snapshot /tmp/claude-settings.png
HOME=$H gtree install-claude --no-mcp     # to capture the "installed" state
```

## Live dev window (`scripts/dev.sh`)

```bash
scripts/dev.sh --repo . --tab network   # a long-lived debug window; rebuilds and restarts on .rs / .svg / Cargo.toml changes
scripts/dev.sh snap out.png             # the running window captures itself (no Screen Recording permission needed)
```

GPUI apps can't swap code at runtime, so "hot reload" = rebuild + restart, usually a few seconds. A failed build keeps the old
window; errors go to `target/dev/build.log`. Keep it open while working on UI instead of repeatedly launching and closing
instances. With no arguments `dev.sh` means `--repo <gtree repo>`; pass `--repo <dir>` to look at another repository.

**Debug instances start in the background** (`crates/gtree-ui/src/background.rs`): the `dev.sh` window, `--snapshot` instances
and anything started with `GTREE_DEBUG_*` don't activate the app or take key focus, and are placed just below your frontmost
window. `GTREE_BACKGROUND=1` forces this (`dev.sh` sets it), `GTREE_BACKGROUND=0` forces foreground. Screenshots and simulated
clicks / keys still work; traffic lights are grey and editor selections aren't drawn (normal for an inactive window). A bare debug
binary shows a "DEV" badge on its Dock icon.

## Launch flags (development / screenshots)

```bash
gtree --repo . --tab network                         # open a view: ai / graph / diff / network (graph and diff are
                                                     # sections of Changes; old names overview / snapshot / timeline / file open ai)
gtree --tab network --select /path/to/worktree       # pre-select a worktree in the network view
gtree --find workspace                               # open cross-file search with this term
gtree --tab network --snapshot out.png [--snapshot-delay 8]   # wait, capture own window to PNG, exit
```

Onboarding switches:

| Variable | Effect |
|---|---|
| `GTREE_NO_ONBOARDING=1` | Never show first-launch onboarding (dev / CI) |
| `GTREE_FORCE_ONBOARDING=1` | Always show it (also under `--snapshot`); doesn't record "seen" |
| `GTREE_ONBOARDING_PAGE=n` | With the above, start at page n (1…6) |
| `GTREE_THEME=light\|dark` | Force theme (default follows the system) |
| `GTREE_REDUCE_MOTION=1` | Behave as with "Reduce motion": fades only, poster frames instead of animations |

```bash
GTREE_FORCE_ONBOARDING=1 GTREE_ONBOARDING_PAGE=3 GTREE_LANG=ja GTREE_THEME=dark \
  gtree --snapshot onboarding-ja-dark-3.png --snapshot-delay 5
```

To see the full first-launch flow without touching your `~/.gtree`: `HOME=$(mktemp -d) gtree`.

**Screenshots.** `--snapshot` captures gtree's **own window** and needs no Screen Recording permission (`screencapture`
without that permission silently captures only the wallpaper and menu bar). Caveats:

- While the screen is locked the capture is a plain white image (no error).
- A window fully covered by others, on another Space, or behind a full-screen app isn't redrawn — you get the first frame
  (skeletons / "loading"). Check the log before concluding data is missing; prefer logs or text dumps such as the terminal
  crate's `GPUI_TERM_DUMP` for automated checks.
- `--snapshot` captures the largest visible window; debug builds accept `GTREE_SNAPSHOT_WINDOW=smallest` for small secondary
  windows.
- If a `window.prompt` opens in a `--snapshot` instance it won't exit; set `GTREE_DEBUG_AUTOCONFIRM=1` to auto-confirm.

**Debug-build input simulation** (all start ~8 s after launch; logical coordinates in a 1280×800 window):

| Variable | Effect |
|---|---|
| `GTREE_DEBUG_MOUSE=<x>,<y>[,<sec>]` | Move the mouse there (hover tooltips) |
| `GTREE_DEBUG_CLICK=<x>,<y>;…` | Clicks in order; also `wait:<sec>`, `wheel:<x>,<y>,<dy>` / `wheel:<x>,<y>,<dx>,<dy>`, `drag:<x1>,<y1>,<x2>,<y2>`, `draghold:…` |
| `GTREE_DEBUG_KEYS=cmd-shift-p;m;enter` | Key presses (may include `wait:<sec>`) |
| `GTREE_DEBUG_PANES=…` | Scripted pane / terminal actions, each step logged as `pane-debug` (e.g. `dump`, `input:<text>`, `window:<path>`, `shell:`, `agent:<provider>:<text>`) |
| `GTREE_DEBUG_OPEN_FILE=<path>` | Open a file at launch |
| `GTREE_DEBUG_START_ACTS="<worktree>:push;…"` | Press start-page buttons (push / pull / rebase / remove / mr / changes / which / files) — use a scratch repo |
| `GTREE_DEBUG_AUTOCONFIRM=1` | Skip confirmation dialogs (the text is still logged) |
| `GTREE_RESTORE_SESSIONS=1` | Restore previous agent sessions in a debug build (use a temporary HOME and a fake `claude` on PATH) |

Fake agents for tests live in `scripts/e2e/fakebin/` (the fake `claude` writes a session log, calls hooks and draws the prompt;
it decodes byte-wise input as single bytes, so use ASCII when typing through `GTREE_DEBUG_PANES`). Phone remote end-to-end
scripts (`scripts/e2e/convo.sh`, `scripts/e2e/phone.mjs`) are described in [mobile.md](mobile.md#testing).

## `gtree worktrees` — for scripts and tools

Structured output on stdout; errors go to stderr with a non-zero exit.

```bash
gtree worktrees | jq '.worktrees[] | select(.merged) | .branch'   # merged branches you can clean up
gtree worktrees | jq '.worktrees[] | select(.dirty).name'         # worktrees with uncommitted changes
```

```jsonc
{
  "repo": "/path/to/main-worktree",
  "default_branch": "main",
  "generated_at": 1788763620,          // unix seconds
  "worktrees": [
    {
      "name": "wt-feature",
      "path": "/path/to/wt-feature",
      "branch": "feat/x",              // "(short oid)" when detached
      "head": "1dedf68",
      "detached": false,               // use this, don't parse the parentheses in branch
      "is_main_worktree": false,
      "is_default_branch": false,
      "is_locked": false,
      "dirty": true,
      "change_count": 3,
      "ahead": 1,                      // relative to upstream; 0 without one
      "behind": 0,
      "pushed": true,
      "merged": false,
      "merge_request": null
    }
  ]
}
```

- **`merged`** — merged into the default branch, **including squash and rebase merges** (a trial merge compares tree oids, see
  `git_ops::is_merged`). Always `false` for the default branch itself and for detached heads — use `is_default_branch` /
  `detached`, don't read it as "not merged yet".
- **`pushed`** — `origin/<branch>` exists, according to the local remote-tracking ref; depends on the last fetch.
  (`ahead`/`behind` are `0/0` without an upstream, which looks the same as "pushed and in sync".)
- **`merge_request`** — always `null` for now (git has no MR concept); reserved so the schema won't change.

## `gtree claude-sessions` — Claude Code history for this repository

Lists sessions that ran in **any worktree** of this repository, newest first. Timing and bytes read go to stderr; stdout is JSON.

```bash
gtree claude-sessions | jq -r '.sessions[] | "\(.ended[:10])  \(.title)"'
gtree claude-sessions | jq '.sessions[] | select(.prompts < .total_prompts)'   # only partly in this repo
```

```jsonc
{
  "repo": "/path/to/repo",
  "worktrees": ["/path/to/repo", "/path/to/wt-feature"],
  "projects_dir": "~/.claude/projects",
  "sessions": [
    {
      "session_id": "5f9d03b8-…",
      "file": "~/.claude/projects/-path-to-repo/5f9d03b8-….jsonl",
      "title": "Code diff context",          // title generated by Claude Code, may be null
      "first_prompt": "This diff should…",   // first human prompt in this repo, truncated to 200 chars
      "started": "2026-10-06T02:07:29.990Z",
      "ended": "2026-10-06T02:49:12.000Z",
      "branches": ["main"],                  // "HEAD" when detached
      "cwds": ["/path/to/repo"],
      "prompts": 10,                         // human prompts inside this repo
      "total_prompts": 10                    // human prompts in the whole session
    }
  ]
}
```

- **Attribution is by each record's `cwd`**, not by the folder name under `~/.claude/projects/`: a session started elsewhere that
  later entered this repo counts, but only the part inside it (`prompts` can be 0 when only the agent worked here).
- **Human prompts** exclude tool results, system wrappers such as `<task-notification>` and interruption notices; messages queued
  while the assistant was working count.
- Deleted worktrees aren't found (they're no longer in `git worktree list`).
- Read-only. A release build scans 600 MB in about 0.5 s.
- `--search "<word> <word>"` prints matches (`session_id` / `title` / `role` / `ts` / `line` / `snippet`), newest first, up to 200.
  Same rules as the AI tab search: all words must match, ASCII case-insensitive, prompts and replies only. `line` is the 0-based line
  in the jsonl file.

## `crates/gtree-ai`

An unused prototype of a direct model client (configured by `GTREE_AI_*` environment variables). It is not a workspace member
and nothing in gtree calls it; gtree doesn't call model APIs itself — the agents do.

## Phone app

Build commands, tests and debug variables for the phone remote (web page, iOS app, `scripts/build-mobile-web.sh`,
`scripts/build-mobile-ios.sh`, `scripts/mobile-native-setup.sh`) are in [mobile.md](mobile.md#building).

## FAQ

**Why not Tauri?** Tauri abstracts away the window material APIs (NSVisualEffectView / Mica), so native translucency isn't
possible; GPUI talks to the platform graphics APIs directly.

**Why not gitoxide's async API?** GPUI's async runtime is async-std; calling gitoxide's sync API on background threads via
`cx.background_executor()` is simpler and easier to control. Write operations shell out to system `git` (inheriting your auth
and hooks).

**Diff performance on large repositories?** `gtree-core::diff` is pure Rust with no FFI; large diffs run on a background thread
while the UI shows a loading state.

**If I `cargo run` gtree from inside Claude Code, will the claude in the AI tab think it is a sub-session?** No. Claude Code
injects `CLAUDECODE`, `CLAUDE_CODE_*` and similar markers into child processes (a child claude would then stop saving its
transcript), and its settings may inject `ANTHROPIC_*` variables; gtree clears them at startup
(`forget_parent_claude_session` in `main.rs`).

**The screenshot of my debug window is blank / stuck on the first frame.** macOS pauses drawing for windows that are covered, on
another Space, or behind a full-screen app. Not a code bug — bring the window forward. Don't rely on screenshots for automated
checks; use logs or text dumps such as `GPUI_TERM_DUMP`.

**Build fails in `vendor/gpui-base` with `#[link_section = "__mod_init_func"] is not supported`.** Your cargo uses Cranelift for
local crates; build with `CARGO_DEV_CRANELIFT=0`.

**"Function not found" errors for code I just wrote, with a shared `CARGO_TARGET_DIR`.** Several worktrees sharing one target dir
can reuse each other's artifacts for workspace crates. `touch` the files you changed to force a rebuild.

**How do I upgrade gpui / gpui-component?** Both come from crates.io and are pinned with `=` in `Cargo.toml`. Each
gpui-component release compiles against exactly one `gpui-pre` snapshot (the pairing is in its repository's root `Cargo.toml`:
`gpui = { package = "gpui-pre", version = "=x.y.z" }`), so `gpui` / `gpui_platform` / `gpui_component` / `gpui_kit_assets` must
change together. `vendor/gpui-base` carries two small patches (`[patch.crates-io]` in the root `Cargo.toml`, marked
"gtree patch"): editor horizontal scroll width by display width, and horizontal scrolling for Markdown code blocks. When
upgrading, check whether upstream fixed them (then drop the patch); otherwise copy the new gpui-base source into `vendor/` and
reapply the diff, and confirm with `cargo tree -d` that only one gpui-base remains. Afterwards screenshot every tab — overlays,
the editor, the terminal and the Graph canvas are the most likely to break silently.

More architecture: [architecture.md](architecture.md) · UI: [ui.md](ui.md) · Status: [status.md](status.md).
