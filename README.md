# gtree

A native Git client for working with AI coding agents (Claude Code and Codex), written in Rust with
[GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui).

- **Know about collisions before they happen.** Agents in different worktrees can see who else is
  changing the same file, and work it out between themselves before it becomes a merge conflict.
- **Delegation that asks you first.** One agent can hand work to another, only after you approve it.
- **Every turn can be undone**, and past sessions are searchable.
- **One inbox** for every agent that is waiting on you, across all your projects.
- Worktree-native Git: branch graph, cross-branch diff, file tree, editor and embedded terminal.

Prebuilt macOS app: <https://gtree.dobbylab.com>

## License

gtree is licensed under the [GNU AGPL v3.0](LICENSE). You can use, modify and redistribute it,
commercially too, as long as you follow the AGPL: share the source of anything you distribute or run
for others over a network. For closed-source use, a commercial license is available: see
[COMMERCIAL.md](COMMERCIAL.md) or write to support@dobbylab.com. Third-party components and
trademarks: [NOTICE.md](NOTICE.md).

## Build

```bash
# Rust nightly (GPUI needs it)
rustup default nightly
# macOS: Xcode Command Line Tools
xcode-select --install

cargo run -p gtree-ui -- --repo /path/to/a/git/repo
cargo test -p gtree-core
cargo build --release -p gtree-ui
```

More in [docs/development.md](docs/development.md). Architecture: [docs/architecture.md](docs/architecture.md).
Some docs refer to internal files (release scripts, task list) that are not part of this repository.

---

## 中文

gtree 是给 AI 编程 agent(Claude Code、Codex)用的原生 Git 客户端,Rust + GPUI 编写。
动手之前就知道会不会和别的 agent 撞车;委派要你点头;每一轮都能反悔;一个「待处理」管所有项目。

**许可证:AGPL-3.0**([LICENSE](LICENSE))。可以使用、修改、再分发,商用也行,但分发或通过网络提供改过的版本时要按 AGPL 公开源码;想闭源使用请取得商业授权,见 [COMMERCIAL.md](COMMERCIAL.md) 或联系 support@dobbylab.com。
