# gtree compared with other agent tools

How gtree lines up against other tools for running AI coding agents. Competitor cells come only from their public sites and docs, checked 2026-12-04.
"Not found" means we could not find it in their docs on that date. It does not mean the feature is missing. Corrections are welcome.

## Feature matrix

| | **gtree** | **Orca** | **T3 Code** | **Paseo** | **Herdr** | **Rex** |
|---|---|---|---|---|---|---|
| What it is | Desktop Git client for agents | Agent IDE + bots | Control plane for coding agents | Agentic dev environment | Agent runtime (app + TUI) | Terminal for agents |
| Desktop OS | macOS (Apple Silicon) | macOS, Windows, Linux | macOS, Windows, Linux | macOS, Windows, Linux | macOS (Apple Silicon), Linux, Windows | macOS (servers: Linux, FreeBSD, Windows) |
| Other clients | Phone web app (iOS app in testing) | iOS, Android | Web, iOS, Android, CLI | Web, iOS, Android, CLI | TUI, iPhone/iPad, Android | iOS |
| License | AGPL-3.0 | MIT | MIT | Apache-2.0 | Apache-2.0 | Free (per press); source not published |
| Agents | Claude Code, Codex, Antigravity; pluggable provider framework for more | Any CLI agent | 10+ named + any ACP agent | 9 named + more via ACP | ~30 listed | Claude Code, Codex, OpenCode, Pi; any terminal agent |
| Isolation for parallel agents | Git worktrees | Worktrees, SSH hosts, cloud VMs | Worktrees, linked machines | Worktrees | Panes/sessions (worktrees not found) | Panes (worktrees not found) |
| **Warns agents *before* two of them edit the same file** | ✅ across worktrees and within one; agents work out who goes first | Not found | Not found | Not found | Not found | Not found |
| Agent-to-agent delegation | ✅ | ✅ orchestration | ✅ `delegate_task` | ✅ | ✅ agents prompt each other | ✅ agents start / message others |
| **You approve each delegation** | ✅ required (or "always allow" per project) | Not found (has decision gates) | Not found (approval only to link a new machine) | Not found | Not found | Not found |
| Undo any agent turn | ✅ checkpoint per turn, restore | Not found | ✅ rewind / checkpoint rollback | Not found | Not found | Not found |
| Inbox / alerts when an agent waits on you | ✅ inbox, native alerts, Dock badge, phone push | ✅ bell, Dock badge, phone | ✅ phone push, Live Activities | Partial: orchestrator is notified; push ? | ✅ | ✅ rich notifications |
| **Same live session: real terminal on desktop, chat view on phone** | ✅ | Partial: chat or terminal, switchable | Chat threads on every client | ? | Terminal on every client | Terminal on every client |
| Remote machines / SSH | 🚧 in development: delegate across your own computers, and an always-on cloud machine (gtree Cloud) | ✅ SSH, remote server, cloud VM | ✅ SSH, linked machines | ✅ SSH, remote daemon, Docker | ✅ SSH machines in one window | ✅ Rex Server, SSH, Tailscale |
| Git: diff / commit / PR | ✅ full client: graph, staging, partial commits, conflicts, MRs | ✅ diff, commit + PR drafts, CI feedback | ✅ diff, commit, push, PR review, issues | ✅ diffs, commits, PRs | Not found | Not found |
| Line comments on AI diffs, sent back to the agent | ❌ not yet | ✅ | ✅ | ? | Not found | Not found |

## Where gtree is different

- **Collisions before they happen.** gtree tracks which files every agent in every worktree is changing, including two agents sharing one worktree. When two of them touch the same file, both agents are told who the other is and what it is doing, and they work out who goes first. You do not find out at merge time.
- **Delegation needs your approval.** An agent can hand a task to another session (Claude Code, Codex or Antigravity, in another worktree), but nothing starts until you approve the request on the desktop or on your phone.
- **One session, two views.** The agent runs unchanged in a real terminal on your Mac. On the phone, the same live session reads like a chat, with answer buttons that match the real prompt on screen.

## Where others are ahead

- **More agents today.** Orca runs any CLI agent; T3 Code, Paseo and Herdr list 9 to 30 agents plus ACP. gtree supports three (Claude Code, Codex, Antigravity) with deep integration, and adds more through its provider framework.
- **More platforms.** Orca, T3 Code, Paseo and Herdr run on Windows and Linux. gtree is macOS on Apple Silicon only.
- **Remote machines, today.** All five can already drive agents on other machines (SSH, remote servers; Orca also cloud VMs). gtree runs agents on the local Mac for now; working across your own computers and an always-on cloud machine are in development.
- **Native phone apps in the stores.** Orca, T3 Code, Paseo and Herdr ship iOS and Android apps; Rex ships iOS. gtree uses a phone web app today, and its iOS app is still in testing.
- **Reviewing AI diffs.** Orca and T3 Code let you comment on diff lines and send the batch back to the agent. gtree does not have this yet.
- **Beyond the desktop.** Orca bots take tasks from Slack, Linear and GitHub. T3 Code can watch a PR and wake the agent on failed checks. Paseo has an SDK and Docker images. Herdr and Rex keep sessions running after you detach, and Herdr also after you quit the app.
- **Licensing.** MIT and Apache-2.0 are more permissive than gtree's AGPL-3.0.

## When to pick something else

- **Orca:** you want any CLI agent, Windows/Linux, cloud VMs, or bots that take tasks from Slack, Linear or GitHub.
- **T3 Code:** you prefer a chat UI across desktop, web and phone, with many providers and deep PR/issue tooling.
- **Paseo:** you want a self-hosted daemon you can script (CLI, SDK, Docker), driven from any device.
- **Herdr:** you live in the terminal, want a light tmux-style runtime, or run agents across SSH machines.
- **Rex:** you want a fast, persistent terminal for agents, with sessions that follow you across machines.

## Sources (checked 2026-12-04)

- gtree: [README](../README.md), [status](status.md), [agent network](agent-network.md), [handoff](handoff.md), [mobile](mobile.md)
- Orca: https://github.com/stablyai/orca · https://orca.dev/docs/cli/orchestration · https://orca.dev/docs/review/annotate-ai-diff · https://orca.dev/docs/notifications · https://orca.dev/docs/cli/worktree-checkpoints
- T3 Code: https://github.com/pingdotgg/t3code · docs in `docs/user/`: [subagents](https://github.com/pingdotgg/t3code/blob/main/docs/user/subagents.md), [remote-access](https://github.com/pingdotgg/t3code/blob/main/docs/user/remote-access.md), [source-control](https://github.com/pingdotgg/t3code/blob/main/docs/user/source-control.md), [diffs](https://github.com/pingdotgg/t3code/blob/main/docs/user/diffs.md), [composer](https://github.com/pingdotgg/t3code/blob/main/docs/user/composer.md), [mobile-notifications](https://github.com/pingdotgg/t3code/blob/main/docs/user/mobile-notifications.md), [thread-sidebar](https://github.com/pingdotgg/t3code/blob/main/docs/user/thread-sidebar.md)
- Paseo: https://github.com/getpaseo/paseo (README, LICENSE, `public-docs/`: orchestration, connectivity, mcp) · https://paseo.sh
- Herdr: https://github.com/herdrdev/herdr (formerly ogulcancelik/herdr) · https://herdr.dev · https://herdr.dev/docs/agents/ · https://herdr.dev/tui/docs/
- Rex (Superlogical): https://www.superlogical.com/rex · https://www.superlogical.com/rex/docs/ · https://www.superlogical.com/rex/docs/automate/agent-skill
