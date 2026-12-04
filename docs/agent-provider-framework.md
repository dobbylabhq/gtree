# Agent provider framework

> 中文版: [agent-provider-framework.zh-CN.md](agent-provider-framework.zh-CN.md)

gtree supports several CLI coding agents — Claude Code, Codex and Antigravity today — through one framework, so adding
another agent takes a small amount of code. There are two layers:

| Layer | Crate / file | Concern |
|---|---|---|
| `AgentProvider` | `crates/gtree-ui/src/agent_providers/` | Launching, resuming, terminal titles, settings, install / connect |
| `HookAdapter` | `crates/gtree-core/src/hook_adapter.rs` | Each agent's hook JSON wire format ↔ gtree's internal events and replies |

## AgentProvider

Implement the trait and register it in `init_registry()`; the start page, the `+` menu, the ⌘T picker, Settings (launch
arguments, connect / install rows), session restore, delegation, handoff and full uninstall all pick it up.

```rust
// crates/gtree-ui/src/agent_providers/mod.rs
pub fn init_registry() -> &'static AgentRegistry {
    REGISTRY.get_or_init(|| {
        let mut registry = AgentRegistry::new();
        registry.register(Box::new(ClaudeProvider));
        registry.register(Box::new(CodexProvider));
        registry.register(Box::new(AntigravityProvider));
        registry
    })
}
```

Required methods:

| Method | Purpose |
|---|---|
| `id()` | Stable id used in storage, config and the CLI (`"claude"`, `"codex"`, `"antigravity"`) |
| `name()` | Display name (`"Claude Code"`, …) |
| `binary_name()` | Executable name looked up on `PATH` |
| `args_prefs_key()` | Settings key for the user's extra launch arguments (e.g. `"claude_args"`) |
| `spawn_command(SpawnContext)` | Program + args for a new session |
| `resume_command(session_id, extra_args)` | Program + args to resume a session |
| `is_detected()` / `find_binary()` | Installed? Where? (may run on a background thread) |
| `parse_title_phase(title)` | Agent state from the terminal title, or `None` |

`SpawnContext` carries `cwd`, `resume`, `prompt` (first message, used by the Inbox and delegation), `extra_args` (from
Settings; empty when delegated) and `delegate_depth`.

Optional methods (with defaults):

| Method | Purpose |
|---|---|
| `short_name()`, `icon()`, `brand_color()` | Presentation |
| `always_visible()` | Always listed on the start page, the `+` menu and the ⌘T picker (Claude Code). Other agents appear there once connected in Settings |
| `before_spawn(cwd)` | Preparation hook (Codex pre-trusts the project directory) |
| `delegated_command(prompt, depth)` | Launch for delegation; exports `GTREE_DELEGATE_DEPTH`, no user launch arguments |
| `parse_title_topic(title)` | The topic part of the title |
| `title_reports_session()` | Whether the title shows if the agent is running and what it's on (true only for Claude Code). If false, tab names come from hook prompts / resumed session titles, and a tab without state counts as "open, idle" rather than a plain shell |
| `continue_command(extra_args)` | "Continue the most recent conversation in this directory" when no session id is known (e.g. `agy --continue`) |
| `prompt_log(workspace)` | The agent's own prompt history `(unix ms, session id)`, used by session restore to recover session ids hooks didn't report |
| `supports_resume()`, `supports_delegation()` | Capabilities |
| `args_placeholder()` | Placeholder for the launch-arguments field |
| `uses_claude_prompt_box()` | Use Claude Code's prompt-box parsing when typing on the user's behalf |
| `install_guide()` | Official install command + docs URL; Settings offers to run it visibly in the embedded terminal |
| `integration()` | Hook / MCP integration (see below) |
| `exec_argv(prompt)` | argv to `exec` the agent in place (`gtree handoff` when the app isn't open) |
| `availability(ctx)` | Installed / signed in / quota, for the handoff decision card. Background thread only; slow checks cached 60 s (`availability_cached`) |

Rendering never scans the disk: detection results are cached in a global (`ProviderDetectState`) refreshed in the
background.

### AgentIntegration

`integration()` returns an `AgentIntegration` with `status`, `install(with_mcp)`, `uninstall(with_mcp)` and
`auto_upgrade`. Implementing it wires up:

- the agent's own row in Settings → Agents (connect / disconnect / repair) — installed only when the user clicks **that**
  row, never as a side effect of connecting another agent;
- `gtree install-agent <id> [--no-mcp]` / `gtree uninstall-agent <id> [--no-mcp]` (plus shortcuts such as
  `install-claude`, `install-codex`, `install-antigravity`);
- automatic upgrade of outdated scripts on startup of the release build;
- full uninstall of gtree, which iterates every provider.

Rules every integration must follow:

- Generate hook scripts with `crate::hook_kit`: whatever happens (gtree missing, too old, crashing, hanging, bad output),
  the agent receives a valid pass-through response for that agent and event; exit code is always 0 and stderr stays quiet.
- Only add / remove gtree's own entries, identified by the full script path. Refuse to modify a config file that isn't
  valid JSON.
- Remember which entries were installed. An entry that was installed but is now missing was removed by the user:
  `status` doesn't report it as missing, and repair / upgrade don't add it back. Only a fresh install adds everything.
- `uninstall` removes gtree's entries, scripts, MCP registration, `*.gtree.bak` backups and the manifest, plus keys or
  files left empty by that — and nothing that belongs to anyone else.

Current integrations: `claude_integration.rs` (`~/.claude/settings.json`), `codex_integration.rs` (`~/.codex/hooks.json`
and `config.toml`, hooks pre-trusted), `antigravity_integration.rs` (`~/.gemini/config/hooks.json` and
`mcp_config.json`).

## HookAdapter

gtree-core's state machine and gtree-net's collision warnings, messages and ledger only understand the unified
`HookEvent` and `HookReply`. Each agent's JSON format is handled by a `HookAdapter`:

| Method | Purpose |
|---|---|
| `id()`, `handles_agent(agent)` | Identity (the Claude adapter also handles Codex, whose hooks use Claude's snake_case format) |
| `matches_payload(v)` | Sniff whether a raw payload is in this format |
| `decode(v) -> HookEvent` | stdin JSON → unified event |
| `encode(event, HookReply) -> Value` | Unified reply → this agent's stdout JSON. Every (event, reply) pair must satisfy `contract(event)` (tested) |
| `contract(event)`, `pass_response(event)` | What a valid / pass-through response looks like for each event |
| `extract_edited_files`, `is_shell_tool`, `extract_shell_command` | Which files a tool call edits; shell tools are attributed by mtime after they run |
| `is_user_question_tool` | Tool calls that mean "waiting for the user" |
| `summarize_tool` | Human-readable summary of a tool call |
| `binary_prefixes()` | Executable names used to find the calling agent in the process tree |
| `extract_transcript_reply(v)` | The last assistant reply from one transcript line |
| `interruption(payload)` | Whether this hook means the agent was forced to stop (quota, network, sign-in…) — see [handoff.md](handoff.md) |

`HookReply` is one of `Pass`, `Context(text)`, `Ask(reason)`, `Deny(reason)`, `BlockStop(reason)`.

**Valid empty responses differ between agents.** Claude Code and Codex accept `{}` for every event. Antigravity's
`PreToolUse` and `Stop` **require** a `decision`: `{"decision":"allow"}` / `{"decision":"stop"}` — `{}` on `PreToolUse` is
treated as a block. And Antigravity's `allow` means "auto-approve", not "no opinion", so it would bypass the user's own
permission settings; events that have no neutral value are not registered at all (`Contract::neutral`). gtree therefore
does not hook Antigravity's `PreToolUse` and records edits from `PostToolUse` instead. Check each agent's official
contract rather than guessing (for agy: `strings ~/.local/bin/agy | grep 'Input/Output Contract'`).

## Antigravity CLI reference

- Executable: `agy` (e.g. `~/.local/bin/agy`)
- First message in interactive mode: `agy -i <prompt>` / `--prompt-interactive` (`-p` is the non-interactive `--print`)
- Resume: `agy --conversation <id>`; continue the latest: `agy --continue` / `-c`
- Settings: `~/.gemini/antigravity-cli/settings.json`
- Hooks: `~/.gemini/config/hooks.json` — `SessionStart` / `PreToolUse` / `PostToolUse` / `PreInvocation` /
  `PostInvocation` / `Stop`; payloads are camelCase protojson over stdin/stdout
- MCP: `~/.gemini/config/mcp_config.json` (or `agy mcp add/remove/list`)

## Adding an agent

1. Add `crates/gtree-ui/src/agent_providers/<name>.rs` implementing `AgentProvider` (the required methods; the rest have
   defaults) and register it in `init_registry()`.
2. If the agent has hooks: implement `HookAdapter` in gtree-core and register it, then add an `AgentIntegration` that
   installs scripts generated by `hook_kit`.
3. If the agent can't report state through its terminal title, leave `title_reports_session()` false and, if possible,
   provide `prompt_log()` so sessions can be restored after a restart.

Settings, menus, subcommands, state dispatch and uninstall need no changes.
