<div align="center">

<img src="assets/icons/logo-256.png" width="112" alt="gtree logo">

# gtree

**One tool where your AI coding agents work together.**
Collision warnings, delegation you approve, one inbox, undo for every turn, and your phone —
for Claude Code, Codex and Antigravity.

[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/dobbylabhq/gtree-releases?label=release)](https://github.com/dobbylabhq/gtree-releases/releases/latest)
![Platform: macOS](https://img.shields.io/badge/platform-macOS%20(Apple%20Silicon)-lightgrey.svg)
![Rust](https://img.shields.io/badge/rust-nightly-orange.svg)

[Website](https://gtree.dobbylab.com) · [Download](#installation) · [Build from source](#building-from-source) · [Contributing](CONTRIBUTING.md) · [中文](README.zh-CN.md)

<img src="docs/images/inbox.webp" alt="gtree inbox: agents waiting for you, files changed in two worktrees, and agents at work" width="900">

</div>

## Why gtree

Running several AI coding agents (Claude Code, Codex, Antigravity) across Git worktrees is fast, until two of them
edit the same file, one silently overwrites the other, or an agent sits waiting for permission
while you are looking at something else. gtree is the place where they work together:

- **Know about collisions before they happen.** gtree tracks which files every agent in every
  worktree is changing. When two of them touch the same file, both agents are told and can work
  out who goes first; you see it in the sidebar too.
- **One inbox for everything waiting on you.** Permission prompts, questions and errors from every
  agent in every project, in one list, with native notifications and a Dock badge.
- **Delegation that asks you first.** An agent can hand work to another worktree or agent, but
  only after you approve it.
- **Every turn can be undone.** Each agent turn is checkpointed (without touching your branches or
  index); restore any turn's files, and search past sessions.
- **Git built in.** Worktree-first sidebar, commit graph, cross-branch diff,
  staging and partial commits, conflict handling, merge requests, a file tree with a code editor,
  and an embedded terminal that runs the agents' own CLIs unchanged.

<table>
  <tr>
    <td><img src="docs/images/start-page-overlap.webp" alt="Start page of a worktree: one file is also being changed elsewhere"></td>
    <td><img src="docs/images/ai-turn-detail.webp" alt="One agent turn: its summary, the files it changed, and Restore to this turn"></td>
  </tr>
  <tr>
    <td align="center">Each worktree tells you what needs doing next</td>
    <td align="center">Every agent turn, its diff, and a one-click restore</td>
  </tr>
</table>

## Supported agents

| Agent | Status |
|---|---|
| [Claude Code](https://docs.anthropic.com/en/docs/claude-code) | Supported |
| [Codex CLI](https://github.com/openai/codex) | Supported |
| [Antigravity CLI](https://antigravity.google) (`agy`) | Supported |

gtree connects through each agent's hooks and an MCP server (`gtree mcp`), installed from
**Settings** with one click. It only adds and removes its own entries in the agents' config files.

## Installation

**Requirements:** macOS on Apple Silicon.

```bash
curl -fsSL https://gtree.dobbylab.com/install.sh | bash
```

Or download the latest `.zip` from the [releases page](https://github.com/dobbylabhq/gtree-releases/releases/latest).
The app updates itself.

Linux and Windows are not supported yet.

## Building from source

**Requirements:** Rust (we develop on nightly; stable is untested), Xcode Command Line Tools, Git.

```bash
rustup default nightly
xcode-select --install

git clone https://github.com/dobbylabhq/gtree.git
cd gtree
cargo run -p gtree-ui -- --repo /path/to/a/git/repo
```

| Task | Command |
|---|---|
| Run | `cargo run -p gtree-ui -- --repo <path>` |
| Test the core library (fast, no UI) | `cargo test -p gtree-core` |
| Test everything | `cargo test` |
| Release build | `cargo build --release -p gtree-ui` |
| Bundle a `.app` | `scripts/bundle-macos.sh` |

Builds from source use the bundle id `com.dobbylab.gtree.dev` and do not auto-update.
More detail in [docs/development.md](docs/development.md).

## Project layout

```
crates/
  gtree-core     Git logic only (gitoxide for reads, the git CLI for writes)
  gtree-net      Cross-project agent network: who is working where, ask / tell / delegate, MCP server
  gtree-ui       The desktop app (GPUI): state entities and views
  gpui-term      Embedded terminal: alacritty_terminal + GPUI rendering
  gtree-remote   Phone remote access (end-to-end encrypted)
  gtree-sim      iOS Simulator integration
  gtree-dnssd    Local network discovery
mobile/          Phone UI
push-relay/      Stateless push relay (Cloudflare Worker), self-hostable
vendor/          Patched gpui-base (see NOTICE.md)
```

Layering rule: `gtree-core` → `gtree-net` → `gtree-ui/state` → `gtree-ui/views`. Views never call
Git directly. See [docs/architecture.md](docs/architecture.md).

## Documentation

| Document | Contents |
|---|---|
| [docs/architecture.md](docs/architecture.md) | Crates, data flow, how the graph, file watching and agent integration work |
| [docs/ui.md](docs/ui.md) | Every screen and its interactions |
| [docs/status.md](docs/status.md) | What is implemented |
| [docs/development.md](docs/development.md) | Environment, build, sub-commands, FAQ |
| [docs/agent-network.md](docs/agent-network.md) | The cross-project agent network |
| [docs/handoff.md](docs/handoff.md) | Handing a task from one agent to another |
| [docs/mobile.md](docs/mobile.md) | Phone remote access |
| [docs/comparison.md](docs/comparison.md) | How gtree compares with similar tools |

Each doc has a Chinese version next to it (`*.zh-CN.md`).

## Contributing

Bug reports, ideas and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md)
first, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

Found a security issue? Do not open a public issue. See [SECURITY.md](SECURITY.md).

## License

gtree is licensed under the [GNU Affero General Public License v3.0](LICENSE).
You may use, modify and redistribute it, commercially too, as long as you comply with the AGPL,
including publishing the source of versions you distribute or offer over a network.
For use the AGPL does not allow, such as in a closed-source product, a commercial license is
available. See [COMMERCIAL.md](COMMERCIAL.md).

DobbyLab also offers optional hosted services — a relay we operate (so you don't need a Cloudflare
account of your own), a managed team tier, and hosted deployment support. No feature of the
software requires them; everything above works without them. See [COMMERCIAL.md](COMMERCIAL.md#hosted-services).

Third-party components and trademarks are listed in [NOTICE.md](NOTICE.md).

## Acknowledgements

gtree is built on [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui),
[gpui-component](https://github.com/longbridge/gpui-component),
[gitoxide](https://github.com/GitoxideLabs/gitoxide),
[alacritty_terminal](https://github.com/alacritty/alacritty) and
[Lucide](https://lucide.dev) icons.
