# Security Policy

## Supported versions

Only the latest release of gtree receives security fixes. The app updates itself; please make sure
you are on the newest version before reporting.

## Reporting a vulnerability

**Please do not open a public issue for security problems.**

Report privately, either:

- through GitHub's [private vulnerability reporting](https://github.com/dobbylabhq/gtree/security/advisories/new), or
- by email to **support@dobbylab.com** with the subject line `[security]`.

Include what is affected (desktop app, phone remote access, relay, push relay, agent hooks / MCP),
the version, steps to reproduce, and the impact you expect.

We will acknowledge your report within 5 working days, keep you updated, and credit you in the
release notes once a fix ships, unless you prefer to stay anonymous.

## Scope

Of particular interest:

- Phone remote access (`crates/gtree-remote`, `mobile/`): pairing, end-to-end encryption, the relay.
- The push relay (`push-relay/`).
- Hooks and the MCP server installed into Claude Code / Codex / Antigravity: anything that lets untrusted input
  run commands or read files it should not.
- The self-updater: anything that could make it install a package we did not sign.
