# Phone remote access

> 中文版: [mobile.zh-CN.md](mobile.zh-CN.md)

Goal: when you are away from your computer you can clear everything that is "waiting for you" in under half a minute,
and still operate the terminal exactly as you would at your desk. This page covers the architecture, the security model,
the UX rules and how to build and test the phone side.

Where things live:

| Part | Path |
|---|---|
| Phone app (web + iOS from one codebase, TSX on the nsh framework) | `mobile/prototype/` |
| Phone app's own Rust module (keychain, Bonjour) | `mobile/prototype/native` |
| Terminal page (runs in a WebView / iframe) | `mobile/prototype/term-web/` |
| Desktop server (HTTP/WS + protocol, no GPUI) | `crates/gtree-remote` |
| Desktop glue (agent state, terminals, diffs → server) | `crates/gtree-ui/src/remote.rs`, `crates/gtree-ui/src/remote/` |
| mDNS registration | `crates/gtree-dnssd` (system `dns_sd`) |
| Relay | separate public repo `dobbylabhq/gtree-relay` (Cloudflare Workers) |
| Push forwarding service for the iOS app | `push-relay/` |

## Product stance

Other phone clients mirror terminals one by one. gtree's phone app is a **dispatch console for the whole agent team**, built
on what only gtree knows:

- relationships between agents (ledger, look / ask / delegate, "A and B are editing the same file");
- precise state from hooks and session logs, so a "waiting for you" card says exactly what to decide and offers buttons;
- but **the terminal is always fully usable** — the console is an addition, not a replacement.

## Architecture decisions

**First principle: use the relay as little as possible.** Every relay round trip is slow (200–500 ms from some regions) and
consumes the user's own relay quota. Connect directly whenever possible, do work locally on the phone, and send only changes,
on demand, batched.

| Decision | What | Why |
|---|---|---|
| One session | The phone attaches to the PTY the desktop already has open; it never spawns its own process | Desktop is the single source of truth |
| Terminal size | **Belongs to the desktop by default**; the phone scales the desktop-sized screen to fit. The phone takes over only when the user taps "Use phone size" (see [Terminal size ownership](#terminal-size-ownership)) | A PTY has one size; glancing from the phone must not shrink the desktop terminal |
| App framework | nsh (TSX UI, Rust core): one codebase for iOS / Android / web | Native controls and feel |
| Terminal state | Desktop alacritty is the only terminal emulator; it splits output into finalized lines (in blocks) + a live screen | Emulate once, phone only draws |
| Terminal on phone | "Terminal timeline": live screen at the bottom (xterm.js), history above, fetched in blocks and cached by fingerprint | Native scrolling; only the live area needs pushing |
| Agents on phone | Claude Code opens in the **conversation view** (reads the session log), with the raw terminal as a secondary entry; Codex and Antigravity open the terminal page | Full-screen Claude Code keeps no scrollback; the others have no session log gtree reads |
| Connection | LAN, Tailscale and relay can all be enabled at once; the phone picks a route | Corporate Wi-Fi often isolates clients |
| Relay | Desktop dials out over WSS; generic tunnel (HTTP / SSE / WS, routed by `sha256(route token)`); Cloudflare Workers free plan (Durable Objects + hibernating WebSockets) — overage errors instead of billing. Run your own (the relay repo has a one-click deploy), or use the relay DobbyLab operates (`relay.dobbylab.com`, optional paid Cloud plan); a team can share one | No port forwarding |
| Encryption | End-to-end: X25519 + HKDF + ChaCha20-Poly1305, keyed by the connection code; the relay sees only ciphertext | The phone gets a shell |
| Where the web page comes from | Never from an arbitrary desktop through a shared relay origin (see [Relay-hosted phone page](#relay-hosted-phone-page)) | A page served through the tunnel could steal other users' secrets |
| WebRTC hole punching | Not done; the transport is an interface so it can be added later | Complexity vs. measured benefit |
| Images | Desktop downscales to phone width; full size only when zoomed past screen resolution; cached on phone | First paint over the relay |
| Scope | Only terminals opened inside gtree can be controlled; external sessions are status-only | gtree doesn't own those PTYs |
| UI language | en / ja / zh in `mobile/prototype/i18n/<area>.ts` (one interface + three consts, `t().<area>.<field>`). Language = setting > phone language > desktop's `lang` > English. The terminal iframe uses `term-web/src/i18n.ts` (`termT()`), switched by a `{t:"lang"}` message | Missing translations fail type-checking instead of silently falling back |

Security baseline: every phone is paired individually and can be removed individually on the desktop; regenerating the
connection code invalidates all phones; the desktop clearly shows when a phone is connected.

## Routes: LAN, Tailscale, relay

Settings → Remote control has three independent switches (preference `remote_routes`, comma-separated; older single-choice
preferences migrate automatically).

- **LAN**: listens on the LAN IP only (never a public interface). The LAN address is re-checked every 10 s in the background
  and re-bound when it changes (Wi-Fi switch / DHCP).
- **Tailscale**: the desktop detects its Tailscale address **only by reading existing network interfaces**. gtree never runs
  binaries inside another app's bundle and never starts or connects Tailscale for the user. If binding fails, the other routes
  still start.
- **Relay**: any relay speaking the same tunnel protocol (URL + secret). The tunnel stays connected while enabled; idle cost is
  only WebSocket heartbeats, which Cloudflare auto-answers without waking the relay.

### Desktop identity

`~/.gtree/remote-host-key` (Ed25519 seed, mode 600; survives connection-code changes). Each `state` frame carries
`host: {key, sig}` with `sig = Ed25519("gtree-host-sig v1" ‖ msg1 ‖ msg2)` over the current handshake. Fingerprint =
first 16 bytes (hex) of `SHA256("gtree-host-id" ‖ pubkey)`. The phone pins it (link `h=`, or on first connect for old links);
afterwards every route must verify and match, and **a pinned desktop that doesn't sign counts as failure** (no downgrade).

### Pairing links (v2)

Built in `gtree-ui/src/remote.rs` (`links`) and parsed in `mobile/prototype/remote/link.ts`; both sides have tests.

- App: `gtree://pair?k=<code>&v=2&h=<fingerprint>&lan=<ip:port>&ts=<ip:port>&relay=<relay host>` — the system camera opens the
  app directly; a custom scheme never touches a server.
- Web: `<page>#k=<code>&v=2&h=…&lan=…&ts=…&relay=…` (page = relay > LAN > Tailscale). Everything secret is after `#`, so it
  never reaches a server log.
- For an https relay only the host is sent; the phone derives the route token from the code (`routeToken`, same as
  `tunnel::route_token`) and builds `https://<host>/c/<token>`.
- Older link formats are still accepted. Addresses in a link are only hints; every connection still runs the code-authenticated
  handshake, host signature and device signature.

The desktop QR code defaults to the app link, with a toggle for the web link (for phones without the app). "Copy" gives the web
link; the app also accepts it via "Paste connection link".

### Route selection on the phone

Pure functions in `remote/route.ts` (`node remote/route.test.mjs`); the full handshake against a fake desktop runs in
`node remote/route-race.test.mjs`.

- `planAttempts`: direct routes (LAN, Tailscale) start together; the relay starts `RELAY_DELAY_MS = 400` later (immediately if
  it is the only route). An https page skips http routes.
- The first route to finish "handshake + first `state` with a valid host signature" wins; the others are dropped. A single route
  reporting "wrong code" doesn't count (a reassigned LAN IP may belong to someone else). If all fail, the reported reason is
  chosen by priority: version > code > wrong computer > unreachable (`pickFailure`).
- While on the relay, `probeDirect()` tries direct routes every 30 s and on returning to foreground; on success the phone
  switches seamlessly: the new channel comes up, events / terminal / conversation re-subscribe on it (conversation resumes from its
  cursor, terminal `init` marked `resume`, unchanged blocks and scroll position kept), then the old channel closes.
- If the current channel drops, all routes are retried immediately, then with backoff 1, 2, 4, 8, 15 s. There is **one** connection
  state: terminal and conversation pages never reconnect on their own.
- Returning to foreground (app `lifecycle()` / web visibility): away ≥ 20 s → new channel; otherwise a 1.5 s liveness probe on the
  current one. Answer buttons stay disabled until the link is confirmed (`source.linkOk`).
- A thin banner shows "Direct · LAN", "Via relay", "Switched to direct"; when disconnected it shows the reason, and tapping it
  shows a per-route diagnosis.

**Why a connection fails** (`remote/diagnose.ts`, `reasonOf`): after the second failure the phone probes `<base>/healthz` and
maps the result to a plain reason — phone offline, computer unreachable, Tailscale off on the phone, relay unreachable, computer
not connected to the relay (502 + `x-relay-tunnel-offline`), computer too slow (504), or up but encryption failed (200).

### LAN discovery (mDNS / Bonjour)

- **Desktop**: while the LAN route is on, registers `_gtree._tcp` on the LAN interface (`gtree-remote/src/mdns.rs` →
  `crates/gtree-dnssd`; system `dns_sd`, no extra permission). **Instance name = first 8 bytes (hex) of
  `HMAC-SHA256(code, "gtree-mdns v1")`, TXT is just `v=1`** — no computer name, no code; only paired phones recognize it.
  Re-registered when the code, route or address changes; done on a background thread. `GTREE_MDNS=0` disables it,
  `GTREE_MDNS_LOCAL=1` makes it local-only (tests).
- **Phone (app only)**: `Bonjour.browse` (dns_sd browse + resolve; does not need the multicast entitlement; `NSBonjourServices:
  ["_gtree._tcp"]`). Browses only after a failed reconnect round (≤ once per 15 s), on foreground without a direct link (10 s),
  and while on the relay (every 2 min). Accepts at most 4 private IPv4 addresses (`mdns.ts::routesFromFound`), adds them as hints
  for the current round only. The web build skips this.
- **Exposure**: someone on the LAN can see that a machine runs gtree remote access, its port, a 16-hex-digit tag and the
  `<hostname>.local` SRV target (macOS already answers for that). They can't see the computer name, the code or any credential.
  The tag is stable until the code changes, so the same machine is recognizable across networks — but the hostname already is.
  Spoofing a tag only yields a route that fails the handshake. The phone never advertises anything.
- **Tests**: shared vectors in `remote/mdns-vectors.json` (regenerate with
  `GTREE_MDNS_VECTORS_OUT=<path> cargo test -p gtree-remote mdns::tests::固定向量`), `node remote/mdns.test.mjs`,
  the discovery case in `route-race.test.mjs`, and `cargo test -p gtree-dnssd` (local register → browse → unregister).

## Pairing and device identity

The connection code alone is not enough: every phone must also be allowed once on the desktop.

- Code correct, device not yet allowed → `403 {"error":"device_pending"}`. The desktop shows "A new phone wants to connect:
  <name> · via <LAN / Tailscale / relay>. Allow?" (expires after 2 min). Denied → `403 device_denied` (the same id won't prompt
  again for 10 min). Global rate limit: at most 3 new prompts per 10 min, otherwise `403 device_limited`; at most 3 pending at once.
- Allowed devices are stored in `~/.gtree/remote-devices.json` (mode 600) and **expire after 30 days unused**. Settings lists
  them; removing one disconnects it immediately. Regenerating the code clears all devices.
- **Device key**: each phone has an Ed25519 key — a non-extractable WebCrypto key in IndexedDB where supported, otherwise a seed
  (`gtree.device.seed`) signed with noble; in the iOS app the seed lives in the keychain. Device id = first 16 bytes (hex) of
  `SHA256("gtree-device-id" ‖ pubkey)`. The `hello` frame carries `key`, `sig`, `ns` with
  `sig = Ed25519("gtree-device-sig v1" ‖ msg1 ‖ msg2 ‖ device)`; a bad signature closes the connection with `bad_signature`.
  Older random ids are bound once to the new key so existing phones don't need to re-pair; after a 30-day grace period unsigned
  phones get `phone_too_old`.
- **Verification code** (to tell your phone from someone else holding the code): both sides independently compute
  `SHA256("gtree-pair-check v2" ‖ k_conf ‖ msg1 ‖ msg2 ‖ Ns)` → first 4 bytes mod 10000. The phone's nonce is committed in msg1
  as `Np = SHA256("gtree-sas-commit" ‖ Ns)` and revealed in `hello`, so a man in the middle can't choose values that collide.
  Shown on the desktop prompt and on the phone's waiting page.
- Code: desktop `gtree-remote/src/ident.rs`, `devices.rs`; phone `remote/ident.ts`, `device.ts`. Vectors:
  `remote/ident-vectors.json` (`GTREE_IDENT_VECTORS_OUT=<path> cargo test -p gtree-remote ident::tests::固定向量`),
  checked by `node remote/ident.test.mjs`.
- Each device row has a "can start new tasks from this phone" switch (`Device::no_task`, on by default).

## End-to-end encryption

- Goal: the relay (and Cloudflare) can neither read nor impersonate; **the connection code is never sent over the network**.
- One WebSocket per phone: `…/__e2e__` (`wss://<relay>/c/<route token>/__e2e__` or `ws://<addr>/__e2e__`). All API calls and
  WebSockets are multiplexed inside it; the desktop decrypts and hands requests to the same handlers.
- Handshake: phone sends `{X25519 pubkey P, nonce Np}`, desktop replies `{D, Nd}`. Both derive
  `HKDF-SHA256(ikm = X25519(..), salt = SHA256("gtree-e2e-salt" ‖ code), info = "gtree-e2e v1" ‖ P ‖ D ‖ Np ‖ Nd)` → one data key
  per direction + a confirmation key; each side sends `HMAC(confirm key, role ‖ transcript)`. Without the code nobody can derive
  the keys; ephemeral keys give forward secrecy.
- Frames: ChaCha20-Poly1305 with a 64-bit per-direction counter as nonce; out-of-order or replayed frames close the channel.
  Inner JSON: `{t:"req",id,method,path,headers,body}` → `{t:"res",id,status,headers}` + `{t:"chunk",id,b}` + `{t:"end",id}`;
  `{t:"wsopen",id,path}` / `{t:"ws",id,d}` / `{t:"wsclose",id}`. Device id and name go in the first frame after the handshake
  (never in URLs).
- **Plaintext `/api/*` is refused** on every route (`403 e2e_required`); only `/healthz` and static files remain.
- Phone crypto: `@noble/curves`, `@noble/ciphers`, `@noble/hashes` (pure JS; works on plain-http LAN pages without `crypto.subtle`).

**Priorities** (`gtree-remote/src/server/outq.rs`): high = WS frames inside the channel (terminal, events), device state, errors;
low = HTTP responses, chunked at ≤ 32 KB, round-robin per request, at most 256 KB per round before reading input again. Opening a
large image never delays terminal echo or answers.

**Protocol version**: after the handshake the phone sends `{t:"hello", device, name, proto, min}`; the desktop answers
`{t:"state", …, proto, min}` (`e2e::PROTO` / `PROTO` in `e2e.ts`; currently 4: signed state, routes, merged handshake). A phone
older than the desktop's `min` gets `phone_too_old` ("rescan to open the latest page"); a desktop older than the phone's `min`
makes the phone stop retrying and ask you to upgrade gtree. Bump `PROTO` when a frame or API meaning changes; bump
`MIN_PEER_PROTO` only when the other side must be new. Added fields need neither.

**Merged handshake** (proto 4): `state` = `{t:"state", state, proto, min, check?, host?, routes?, hello?, agents?, asig?}`.
`routes` (`[{kind, base}]`) is included **only once the device is allowed**. `hello` and an `agents` snapshot ride along, and the
events socket is opened with `?have=<asig>` so the same snapshot isn't pushed twice. Connecting takes 2 round trips.

### Relay-hosted phone page

On a shared relay, letting each desktop serve the page through its tunnel under the same origin would let anyone serve a
malicious page and read other phones' stored secrets. So:

- The relay serves **one fixed build** at its root (`scripts/sync-page.sh <gtree repo>` in the relay repo runs this repo's
  `build-mobile-web.sh`), with CSP headers.
- `/c/<token>/__e2e__` and `/c/<token>/healthz` are forwarded to the desktop; other `GET /c/<token>/…` redirect to `/?r=<token>`
  (old QR codes and home-screen icons keep working); everything else is 404.
- The desktop (`tunnel.rs`) reads the relay's `/healthz` `pages` field; if ≥ 1 its QR is
  `https://<relay>/?r=<route token>#k=<code>` (`tunnel::hosted_page_url`) and only `/healthz` and `/__e2e__` are forwarded to the
  local server. Older self-hosted relays keep the old `/c/<token>/#k=…` format and settings suggest updating.
- On LAN / Tailscale the desktop serves the page itself.

## Desktop API (inside the encrypted channel)

JSON; times are unix seconds.

| Endpoint | Purpose |
|---|---|
| `GET /api/hello` | `{ name, version, lang }` (folded into `state` for proto 4) |
| `GET /api/agents` | Projects / worktrees / agents: `id` (session id), `tab`, `agent`, `phase` (`idle` / `working` / `tool` / `waiting` / `error`), `detail`, `prompt`, `updated_at`, `waiting?: { kind: "permission"/"question"/"idle", text, command?, options?, fp? }`; plus `delegates[]`, `starters[]`, per-worktree `main` / `active_at` |
| `WS /api/events` | Pushes `{ t: "agents", … }` on change; 15 s ping |
| `POST /api/answer` | `{ tab, key, fp }`: presses an option key (`"1"`…`"9"` / `"esc"`) in that terminal. Number keys must echo `waiting.fp`; the desktop re-reads the screen and answers `409 prompt_changed` if it differs, `400 missing_fp` if absent, `409 not_embedded` for non-gtree terminals |
| `POST /api/delegate` | `{ id, approve }` for a delegation card; `409 gone` if already handled elsewhere |
| `POST /api/task` | `{ path, agent, prompt, rid }` → `{ tab }`: start a new task (see below) |
| `WS /api/tl/<tab>` | Terminal timeline |
| `WS /api/convo/<tab>?sid=&epoch=&off=` | Conversation view |
| `GET /api/file?tab=&path=&w=<px>` | An image path tapped in a terminal (relative to that terminal's directory), downscaled to `w` |
| `GET /api/image?path=&file=&rev=old\|new&w=<px>` | A worktree image (`new` = working tree, `old` = HEAD), downscaled to `w` |
| `GET` / `POST /api/push` | Push: the desktop's VAPID key and this device's state / hand over a Web Push subscription or an `apns` ticket |
| `WS /api/term/<tab>` | Older whole-screen terminal sync, kept for compatibility (the phone uses `/api/tl`) |
| `/api/changes`, `/api/diff` | Reserved; the desktop answers `501 not_implemented` |

Notes:

- `waiting.kind = "idle"` (turn finished) shows as "done" in **All**, not in the **Waiting** stack.
- **Prompt options are read from the terminal screen** (`gtree_core::cc_prompt`, enriched in `gtree-ui/src/remote/prompt.rs`):
  real option numbers and labels, the question, a `detail` block, `truncated`, and a fingerprint `fp`. If the screen isn't
  recognized there are no options and the phone offers only "Answer in terminal". The phone maps option 1 → "Allow", options
  starting with "No" → "Deny", "always allow" → "Always allow this kind" (with the original text as scope; not offered for
  high-risk commands). Mapping on the phone: `remote/map.ts` (`node remote/map.test.mjs`).
- **Delegation cards**: another agent asking through gtree to open a tab / send / interrupt / ask you. They join the Waiting queue
  (id `d:<id>`) with only Deny / Approve; unverified ones are amber and need a long press; "always allow this project" is
  desktop-only. Approval runs the same `rpc_decide` as on the desktop with all guardrails, and takes effect once.
- **Starting a task from the phone** (`api_task`, `RootView::remote_start_task`): `path` must be exactly a worktree of an open
  project; the agent (Claude Code, Codex or Antigravity) must be installed and delegatable (`starters` in `/api/agents`). It runs the same code as ⌘T-with-a-prompt on the desktop, including
  answering Claude Code's "trust this folder" prompt. `rid` makes retries idempotent. Errors: `403 task_disabled`,
  `404 no_worktree`, `422 no_agent` / `bad_prompt`, `501` (desktop too old), `503 failed`. The phone UI
  (`pages/NewTask.tsx`, default line picked by `newtask.ts::pickDefault`) avoids worktrees with a busy agent and shows an amber
  warning if you pick one anyway.

## Terminal

### Terminal timeline

The phone shows one continuous terminal identical to the desktop: the bottom **live area** is the current screen (cursor, menus,
spinners; tap for keyboard), and scrolling up flows seamlessly into **history**.

- Data model: a session is an append-only sequence of numbered lines. Finalized lines are grouped 256 per block; a block never
  changes, so it has a fingerprint and the phone caches it forever. A small directory (line count, block fingerprints, anchors)
  is sent first so the scrollbar is right immediately.
- Desktop (`gpui-term/src/timeline.rs`): keeps its own append-only copy of finalized lines (alacritty has no scrolled-out counter
  and its indices shift once scrollback is full), re-joins soft-wrapped lines so the phone re-wraps at its width; 30k lines per
  terminal (5k for shell-only tabs), dropping whole old blocks. While remote access is on, every embedded terminal is collected.
  `shown_from` tells the phone which history lines are currently pulled back onto a taller screen so they aren't shown twice.
- Protocol: `WS /api/tl/<tab>` (`gtree-remote/src/timeline.rs`, session logic `gtree-ui/src/remote/tl.rs`), JSON. While following:
  at most one message per 125 ms, the first change after quiet goes out immediately; when scrolled up, a `more` count once a
  second. Input is coalesced per frame; history scrolling is entirely local.
- Phone (`term-web/src/timeline.ts`): history and xterm share **one native scroll container in the same WebView** (two scroll
  containers can't hand off a swipe). xterm has zero scrollback and occupies the bottom screen; history is virtualized by block.
  Block cache (`remote/term.ts`): memory + Storage, LRU capped at 2M characters.
- Full-screen Claude Code runs in the alternate screen and leaves no scrollback, so for it the timeline shows only the current
  screen — use the conversation view for full history. gtree does not change Claude Code's rendering mode for the phone.
- Known limits: `clear` followed by identical output within one sync tick may be missed; scroll position resets to the bottom on
  reconnect.
- Measured on LAN: key-to-echo median 12 ms.

### Terminal size ownership

- **Default: the desktop owns the size.** `init` / `live` carry `own` (default `false`). The phone shows the desktop's columns ×
  rows scaled to its width; pinch zooms up to 4× with horizontal panning. A thin bar says "Shown at computer size · Use phone size".
- **"Use phone size"** sends sizes with `take`; only then does the desktop resize. The desktop draws the terminal centered at the
  phone's size with a frame and a bar "Phone is using this terminal · click to take back"; the tab gets a "phone" suffix.
- **Taking back**: clicking, typing (⌘ shortcuts excluded) or focusing that terminal on the desktop, or clicking the bar. On the
  phone, turning the switch off, locking / backgrounding, disconnecting or leaving the page releases it; it is not reclaimed
  automatically.
- Per terminal; changes are debounced (≥ 800 ms between owner-driven resizes). `own` is computed from ownership
  (`Terminal::phone_owner`), not from the current grid size.
- Code: state machine `gpui-term/src/size_owner.rs`; `Terminal::{remote_resize, remote_release, desktop_claim, phone_owner}`;
  phone `term-web/src/page.ts` + `remote/term.ts` (`node remote/term-size.test.mjs`).

### Keys bar

Above the keyboard: Esc, Tab, ⇧Tab (labelled "mode": sends `ESC [ Z`, cycling Claude Code's permission modes), arrows, Ctrl,
^C, ↩. ↩ and ^C sit at the far right; ^C needs a long press while an agent is working. Buttons call `preventDefault` so they
never steal focus.

## Conversation view

The default way to view Claude Code on the phone (`mobile/prototype/pages/Chat.tsx`, demo `?demo=1&screen=chat`). The agent keeps
running in the desktop terminal; everything the phone does is typing into that terminal for you — no extra Claude hosting, no extra
tokens, gtree never sits between Claude Code and the model API.

- Layout: your messages on the right; answers as full Markdown; consecutive thinking / tool calls fold into one "work log" card;
  multiple-choice questions as their own card; turn separators, interruptions, background-task completions.
- Bottom: status line (thinking · N s / running X · N s / waiting for permission), "Mode" (= ⇧Tab, showing the mode read from the
  status bar), "/ commands" (`/compact`, `/clear` + the session's skills), image attach, Send — which becomes "hold to stop"
  (= Esc) while working; messages sent then are queued by Claude Code.
- Not on the phone: switching model (`/model` changes the global default), menu commands, new sessions, diffs, sub-agents,
  rewind / fork.
- Data: `gtree_core::convo` parses the session log with an allowlist (raw API requests and full file contents in tool results are
  never read or sent); tool output is limited to 6 lines. Protocol (`gtree-remote/src/convo.rs`): `init` with the last 3 turns
  (read from the end of the file), then `ev` batches every 250 ms, `before` / `page` for older history, `reset` on `/clear`,
  `status` on change. Reconnects resume from a cursor (session id, rewrite count, offset). Only the conversation currently being
  viewed is streamed. A freshly started tab with no log yet answers `{t:"starting"}` and attaches when the log appears.
- Sending (`say`) goes through `RootView::say_to_tab_with` (`views/say.rs`): only when Claude Code is running, not on a prompt, and
  the input box holds no half-typed text of yours (the dim suggestion doesn't count). Rejections show "not delivered + reason".
- Images: resized to 2048 px long edge, sent in 96 KB chunks (`img`, ≤ 8 MB, format sniffed), saved under
  `~/.gtree/uploads/<tab>/`, then bracket-pasted as a path so Claude Code attaches it as `[Image #n]`.

## Push notifications

- **What**: an agent starts waiting for permission / asks a question, or a delegation card needs approval. Not "turn finished".
  Each (card, wait start) is pushed once; nothing already waiting at startup; nothing while the phone is visibly on the Waiting page
  (the phone reports `{t:"vis",v:false}` when backgrounded; 45 s without requests also counts as away).
- **Content**: only a title ("<worktree> is waiting for permission / has a question", "A delegation needs approval"), a fixed
  "Tap for details" and the card id. **Commands, question text and delegation bodies never go into a push** (they would show on the
  lock screen) — `gtree_remote::notify::payload`. Tapping opens that exact card.
- **Web Push**: the desktop signs with its own VAPID key, encrypts with the phone's keys and posts directly to Apple / Google /
  Mozilla — **not through the relay**. Browsers only allow push over https, so it needs the relay page; on iPhone only for a page
  added to the Home Screen (iOS 16.4+). Toggle on the phone (Settings → Push); the desktop's device list shows "push on" and can
  stop it.
- **iOS app**: apps can't receive Web Push. The phone registers with a push forwarding service (`push-relay/`, default
  `push.dobbylab.com`, self-hostable; see its README) to get a ticket and hands ticket + push key to the desktop via
  `/api/push { apns }`. The desktop encrypts the same payload, signs it with its host identity and sends it to the forwarding
  service, which relays it to APNs. The lock screen shows only a generic sentence; the app decrypts the details. Same rules as
  Web Push (`notify.rs`); only the transport differs (`notify::Via`). A self-hosted forwarding service is only useful for an app
  you sign yourself (your bundle id + your APNs key).

## iOS app

Why an app: a web page opened from `http://<LAN IP>:<port>` stores its keys per origin, so an IP change or cleared Safari data
loses the pairing, and a fixed https page can't reach plain-http LAN addresses (mixed content). The app pairs once and remembers.

Phases:

0. Installable app: `gtree://pair` pairing via the system camera, foreground / background handling with nsh `lifecycle()`
   (both app and web go through `Remote.resume`), local-network usage description, bundle id `com.dobbylab.gtree`. — done
1. Multiple routes at once + automatic route choice (above). — done
1b. Start new tasks from the phone (above). — done
1c. Interaction and performance — done: a cached `/api/agents` snapshot per desktop (`remote/snapshot.ts`) is drawn instantly
   on open, marked as stale, with answer buttons disabled until connected; answer delivery feedback ("sending…" → "delivered");
   Claude Code opens in the conversation view; the web build lazy-loads the terminal page (`pages/lazy.tsx`).
2. Native shell — keychain and LAN discovery done, Universal Links prepared:
   - The app's Rust module: `nsh.json` `"rust": "native"`, crate `mobile/prototype/native` (`gtree/native` exports `Keychain`,
     `Bonjour`). The web build links it as wasm with `available() == false`, so TS falls back automatically.
   - **Keychain**: connection config (`gtree.remote`), legacy device id (`gtree.device`) and the device key seed
     (`gtree.device.seed`) are stored with `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, not synced to iCloud; they survive
     deleting and reinstalling the app (no re-pairing). On first launch after upgrade they are migrated from Storage
     (write → read back → compare → only then delete). If the keychain can't be read, Storage is used. Rules are pure functions in
     `remote/secure.ts` (`node remote/secure.test.mjs`), wiring in `remote/secret.ts`. To forget a computer completely use
     Settings → "Disconnect this computer".
   - **Universal Links** (not enabled): the app already accepts `https://<site>/pair#k=…&v=2&h=…` (`link.ts`, same parameters as
     `gtree://pair`, all after `#`), but nsh's `SceneDelegate` doesn't forward `NSUserActivityTypeBrowsingWeb` yet. The AASA file
     would match only `/pair`. The connection code must stay after `#` and never move into the path or query (it would end up in
     access logs, history and `Referer`).
3. Push via the forwarding service — desktop and service done, app side pending nsh support.
4. App Store release (Face ID for high-risk approvals, Live Activities) — not started.

### Building

```bash
# nsh source for the app's Rust module (writes mobile/prototype/.cargo/config.toml, not committed)
scripts/mobile-native-setup.sh [nsh repo]          # or set NSH_SRC / NSH

# Web build → mobile/prototype/dist-web/gtree/ (needs the nsh CLI; Homebrew llvm is used for the wasm target)
NSH=<path to nsh> scripts/build-mobile-web.sh [out dir]

# iOS simulator build → mobile/prototype/dist-ios (stable toolchain with aarch64-apple-ios-sim)
NSH=<path to nsh> scripts/build-mobile-ios.sh [out dir]
xcrun simctl install <device> <out dir>/gtree.app && xcrun simctl launch <device> com.dobbylab.gtree
```

- `build-mobile-ios.sh` links `application-identifier` / `keychain-access-groups` into the binary's `__TEXT,__entitlements`
  section so the keychain works in the simulator (without it the app falls back to Storage, by design).
- `xcrun simctl launch --stdout=<file>` shows `console.log`. Don't put that file under `/tmp`: the simulator maps `/tmp` into the
  device's own `data/tmp`.
- The web build's CSP needs `'unsafe-inline'`, `blob:` and `'wasm-unsafe-eval'` (the nsh runtime builds an import map in a
  same-origin iframe); test CSP changes in a real browser console, not just with `curl`.
- `scripts/bundle-macos.sh` packages the web build into `Contents/Resources/mobile-web` (with precompressed `.br` / `.gz`); the
  web page and the desktop binary must come from the same commit.

## UX rules

1. **Open to what needs you**: the home screen is **Waiting**, ending in a clear "all done".
2. **One thing at a time, one tap**: main actions in the thumb zone; button text is the outcome ("Allow", not "OK").
3. **Dangerous actions need an explicit tap**; swipes only for "later / skip".
4. **No implementation words** (hook, PTY, jsonl…).
5. **Four colour meanings** (same as desktop): red = needs you, amber = risky, teal = AI working, green = git additions only;
   everything else grey; no purple / indigo; at most one filled element per row.
6. Every tap gives instant feedback; every wait shows progress.
7. Animations follow the finger and can be interrupted; Reduce Motion switches to fades.
8. Variable-length blocks have a maximum size and scroll or collapse.
9. Disconnects aren't scary: auto-reconnect on return, a thin banner, no dialogs.
10. Check light / dark, portrait / landscape, large text. In landscape (height < 520) Waiting cards go side by side so the command
    isn't squeezed out by the answer buttons.

**Preventing mistakes**:

- Risk levels: deleting, pushing, installing dependencies, changing CI → amber card with a plain-language sentence, no "always
  allow", long-press to allow. "Always allow" states its exact scope and never allows by command prefix.
- A new card ignores taps for its first 0.5 s; "Allow" shows "Allowed · Undo" for about 2 s before it is sent.
- Same button layout everywhere: full-width "Allow" at the bottom, "Deny / Always allow" above it, scope as small text below.
- Irreversible actions (disconnect, forget) expand an inline confirmation with consequences; no modal.
- Tapping a notification opens that card, not the top of the stack.

**Terminal**: long-press to select and copy (fallback "select text" sheet); IME composition is not sent until committed; image
paths open the image viewer.

**Image viewer**: zoom from the tap point, drag down to dismiss, pinch and double-tap zoom, swipe between images, checkerboard
for transparency; before / after comparison (slider / overlay / side by side) on the Changes page.

## Testing

Every feature goes through: a product-perspective review of the design, an architecture check against the decisions above, a real
run, and a pass over the UX rules.

- Unit tests (phone): `node mobile/prototype/remote/<name>.test.mjs` (route, route-race, link, diagnose, map, ident, mdns, secure,
  snapshot, term-size, e2e) and `node mobile/prototype/newtask.test.mjs`. Modules that import i18n pull in nsh; tests stub it.
- Demo screens without a desktop: `?demo=1&screen=<name>` (onboarding, pairing, switching computer, `remote:<route>`,
  `reconnect:<reason>`, `long`, `empty`, `stale`, `chat` …; see `previewScreen` in `remote/boot.ts`).
- **End to end without your real HOME or a real Claude**:
  `scripts/build-mobile-web.sh <dir>` → `scripts/e2e/convo.sh <dir>/gtree` (temporary HOME and repo, debug build with remote access
  on, phones auto-allowed, the tab runs `scripts/e2e/fakebin/claude`, which writes a session log, calls hooks, draws the prompt and
  status bar and logs received keys / pastes / images to `fake.log`) → `node scripts/e2e/phone.mjs <url> <screenshot> <wait>
  '<steps>'` (headless Chrome over CDP emulating 390×844; steps `tap` / `long` / `type` / `file` / `shot` / `eval`). Set
  `PHONE_LANG=ja-JP` to change the phone's system language.
- Browser testing: emulate the viewport with CDP `Emulation.setDeviceMetricsOverride` (not `--window-size`); use a fresh profile
  after rebuilding (service worker cache), but note each new profile is a new phone and too many hit `device_limited`.
- Debug env vars: `GTREE_REMOTE=1` (enable remote in a debug build, use with a temporary HOME), `GTREE_REMOTE_ROUTES=lan,relay`
  (override routes), `GTREE_DEBUG_ALLOW_DEVICES=1` (auto-allow phones and log the web and app links), `GTREE_DEBUG_PANES` commands
  `remote:<lan,relay>` (change routes while running), `termsize`, `claim:<n>`; `GTREE_DEBUG_OLD_POLL=1` (old polling intervals,
  for latency comparisons).
- iOS: run at least once in the simulator; gestures, keyboard and performance count as done only after a real-device check.

## Known limitations

- Timeline: no jump-to-prompt UI yet, paths in history aren't tappable, scroll position resets on reconnect.
- The Changes / diff pages exist only with demo data (`?demo=1`); the desktop doesn't serve `/api/changes` / `/api/diff` yet.
- Conversation view: "desktop input has a draft" rejection and resume-after-disconnect are covered by unit tests only.
- Not yet verified on a real device: local-network permission prompt, keychain under device signing, Universal Links, app push.
- nsh gaps that need host-side native code: remote push, Live Activities, Face ID, Universal Link delivery; on iOS the WKWebView
  input accessory bar can't be hidden yet.
