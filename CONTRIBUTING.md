# Contributing to gtree

Thanks for your interest in gtree! Bug reports, ideas and pull requests are all welcome.
By participating you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting bugs and requesting features

- Search [existing issues](https://github.com/dobbylabhq/gtree/issues) first.
- Use the issue templates. For bugs, include your gtree version (Settings → About), macOS version,
  which agent you were using, and steps to reproduce.
- Security issues go to [SECURITY.md](SECURITY.md), not to a public issue.

## Development setup

```bash
rustup default nightly
xcode-select --install
cargo run -p gtree-ui -- --repo /path/to/a/git/repo
```

See [docs/development.md](docs/development.md) for sub-commands, debug environment variables and
the FAQ. Use a throwaway repository and a temporary `HOME` when testing anything that writes to
`~/.claude`, `~/.codex` or a Git repository.

## Before you open a pull request

1. For anything larger than a small fix, open an issue first so we can agree on the approach.
2. Keep each pull request to one change.
3. Run the tests, and check that `cargo clippy --workspace` adds no new warnings in the code you touched:
   ```bash
   cargo test --workspace
   ```
   The codebase is not formatted with `rustfmt`. Please do not reformat code you did not change;
   match the style around your edit.
4. Tests that depend on commit order must pin `GIT_AUTHOR_DATE` / `GIT_COMMITTER_DATE`
   (for example `@1000 +0000`); otherwise they are flaky.
5. Changed the UI? Attach before / after screenshots.

## Code conventions

These matter most; [docs/architecture.md](docs/architecture.md) has the full picture.

- **Layering.** `gtree-core` knows only Git. Views never call gitoxide directly; they read
  state entities. Business logic lives in the entity, views just render.
- **Long lists use `uniform_list`** (virtual scrolling) with equal-height rows. Never render a long
  list with `div().overflow_y_scroll().children(..)`.
- **Heavy Git work runs on `cx.background_executor()`**, never on the UI thread.
- **All UI text goes through `crate::i18n::t()`** and is added in English, Japanese and Chinese
  at the same time (the build fails if one is missing). No string literals in views.
- **Colors come from `views/tokens.rs`.** Four meanings only: `danger` (needs you), `warn` (risky),
  `ai` (an agent is working), `ok` (Git's own green). Everything else uses the theme's greys.
- **Hooks installed into other tools must never break them.** Always exit 0, never write to
  stderr, and emit a valid "allow" response for that agent and event even when gtree is missing
  or crashes. Generate scripts with `hook_kit`; only add or remove gtree's own entries.
- **Animations** use damped interpolation and only drive re-renders while they run.

## Commit messages

We use [Conventional Commits](https://www.conventionalcommits.org/): `feat(ui): …`, `fix(core): …`,
`docs: …`, `test: …`. English or Chinese are both fine.

## Licensing of contributions

gtree is licensed under the [AGPL-3.0](LICENSE) and is also offered under a commercial license
(see [COMMERCIAL.md](COMMERCIAL.md)). So that we can keep doing both, by submitting a pull request
you confirm that:

1. you wrote the contribution, or otherwise have the right to submit it; and
2. you license it under the AGPL-3.0, **and** grant DobbyLab a perpetual, worldwide, non-exclusive,
   royalty-free license to use, modify, sublicense and distribute it under other license terms,
   including the commercial license.

You keep the copyright to your contribution. Please add a `Signed-off-by` line to your commits
(`git commit -s`) to confirm this.
