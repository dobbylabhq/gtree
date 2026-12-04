# Notices

Copyright (C) 2026 tzyito (DobbyLab)

gtree's own code is licensed under the GNU AGPL v3.0 only (see `LICENSE`).
The following third-party components keep their own licenses, which take precedence for those files. All of them are compatible with the AGPL-3.0.

| Component | Location | License | Notes |
|---|---|---|---|
| gpui-base (from gpui-component by Longbridge) | `vendor/gpui-base/` | Apache-2.0 (`vendor/gpui-base/LICENSE-APACHE`) | **Modified.** Every change is marked with the comment `gtree patch`. |
| Lucide icons | `assets/icons/lucide/` | ISC (`third_party/lucide-LICENSE.txt`) | Except the agent logos listed below. |
| Sarasa Mono SC (subset) | `mobile/prototype/term-web/fonts/` | SIL OFL 1.1 (`Sarasa-OFL.txt` next to the font) | Subsetted. |
| Rust crates | `Cargo.lock` | Each crate's own license (MIT / Apache-2.0 / MPL-2.0 / …) | Pulled from crates.io at build time, not vendored. |

## Trademarks

`assets/icons/lucide/agent-claude.svg`, `agent-codex.svg` and `agent-antigravity.svg` depict
Claude (Anthropic), Codex (OpenAI) and Antigravity (Google). Those names and marks belong to their
owners; they are used only to identify which agent a session runs, and no endorsement is implied.
They are not covered by gtree's license.

"gtree" and the gtree logo are trademarks of DobbyLab. The license for the code does not grant
rights to use them for a fork or a derived product.
