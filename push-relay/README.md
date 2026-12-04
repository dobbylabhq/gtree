# gtree push relay (push-relay)

> 中文版: [README.zh-CN.md](README.zh-CN.md)

Push notifications to the gtree iOS app go through Apple's APNs, and sending to APNs requires a `.p8` key that can push to
**every user of the app** — it can't be shipped to everyone's computer. So a relay sits in between that only forwards and
**stores nothing**: the computer hands it encrypted content, and it passes it on to APNs. This directory is that relay, a
Cloudflare Worker.

## What it does and what it can see

```
phone ──① POST /v1/register {token, env, host, lang}──▶ relay ──▶ { ticket, exp }   (ticket encrypted with the relay's own key)
phone ──② ticket + push key (over gtree's encrypted channel)──▶ computer
computer ──③ POST /v1/push {ticket, ts, collapse, e} + Ed25519 signature──▶ relay ──④ HTTP/2 + JWT──▶ APNs ──▶ phone
```

- **Stores nothing**: no KV / D1 / Durable Objects. The device token is sealed inside the ticket (AES-256-GCM, only the
  relay can open it); the computer keeps the ticket.
- **Only forwards signed requests**: push requests must be signed with the computer's Ed25519 private key; the public key
  was sealed into the ticket when the phone registered (the computer whose fingerprint was pinned at pairing).
- **End-to-end encrypted content**: `e` is encrypted by the computer with the push key the phone provided
  (ChaCha20-Poly1305); the relay and Apple only see ciphertext.
- **Fixed lock-screen text**: the "an agent is waiting for you" line is taken from a fixed per-language table in the relay
  (`src/texts.ts`); the computer can't change it.
- **No logs**: tokens, tickets, ciphertext and IPs are never printed; observability is off in `wrangler.toml`. Only APNs
  errors log one line: status code + Apple's reason.
- **Only talks to Apple**: destinations are hard-coded to `api.push.apple.com` / `api.sandbox.push.apple.com`.

### API

| Endpoint | Request | Response |
|---|---|---|
| `POST /v1/register` | `{ "v": 1, "token": "<device token hex>", "env": "production\|development", "host": "<computer Ed25519 public key, base64url>", "lang": "zh\|en\|ja" }` | `200 { ticket, exp }`; `400 { err }` (`bad_token` / `bad_env` / `bad_host` / `bad_lang` / `bad_request`); `413`; `415` (not `application/json`); `429` |
| `POST /v1/push` | Header `X-Gtree-Sig: base64url(Ed25519(computer private key, "gtree-push v1\n" ‖ raw request body))`; body `{ "v": 1, "ticket", "ts": <unix seconds>, "collapse"?: "<≤64 of [A-Za-z0-9_-]>", "e": "<base64url, 28–2048 bytes decoded>" }` | `200 { ok: true }`; `401` (`bad_ticket` / `bad_sig` / `stale`: clock skew > 5 minutes); `410` (`expired` ticket / `gone` device token invalid) — the computer deletes the ticket on 410; `429`; `502 { err: "apns", status }` (APNs error, `status: 0` = couldn't connect) |
| `GET /v1/health` | | `200 { ok: true, v: 1 }` |

Tickets are valid for 30 days. Rate limits (in-memory per Worker instance — approximate, but enough to stop a single
source hammering it): register 10/hour per IP; push 60/hour and 300/day per ticket; after 30 failed push verifications per
IP per hour, straight 429. Optionally add a Rate Limiting binding (see `wrangler.toml`).

APNs request: `POST /3/device/<token>`, headers `authorization: bearer <JWT ES256>`, `apns-topic`,
`apns-push-type: alert`, `apns-priority: 10`, `apns-expiration: now + 1 hour`, `apns-collapse-id`; body
`{ aps: { alert: { title, body }, sound, mutable-content: 1, thread-id }, g: { v: 1, e } }`. The JWT `iat` is rounded to
30 minutes (Apple requires rotating it every 20–60 minutes).

## Self-hosting

**Limitation first**: an APNs `.p8` key can only push to apps of the team that issued it. **The App Store gtree
(`com.dobbylab.gtree`) can only use DobbyLab's `push.dobbylab.com`** — you don't have that key. Self-hosting is only
useful for **an app you sign yourself** (your bundle id + your team's APNs key). The gtree desktop app needs no setting:
when the phone registers it tells the computer which relay signed its ticket, and the computer sends there.

You need: a Cloudflare account (the free plan is enough, see limits below), an Apple Developer account, Node ≥ 22.18.

1. **Apple developer portal** (Certificates, Identifiers & Profiles):
   - Enable Push Notifications for your App ID and regenerate profiles; the app's entitlements need `aps-environment`.
   - Keys → create a key with Apple Push Notifications service (APNs). If possible restrict it to your bundle id
     (topic-specific); you can create separate sandbox / production keys. The `.p8` **can be downloaded only once** —
     keep an offline backup. Note the key id and team id.
2. **Config**: set `APNS_TEAM_ID` and `APNS_TOPIC` (your bundle id) in `wrangler.toml`; enable `routes` for a custom
   domain.
3. **Secrets** (as secrets — never in files or git):
   ```sh
   npm install
   # ticket key: 32 random bytes, base64url
   node -e 'console.log("1:" + require("crypto").randomBytes(32).toString("base64url"))' | npx wrangler secret put TICKET_KEYS
   echo -n '<key id>' | npx wrangler secret put APNS_KEY_ID
   npx wrangler secret put APNS_KEY_P8 < AuthKey_XXXXXXXXXX.p8
   # optional: a separate sandbox key
   # echo -n '<id>' | npx wrangler secret put APNS_SANDBOX_KEY_ID
   # npx wrangler secret put APNS_SANDBOX_KEY_P8 < AuthKey_YYYYYYYYYY.p8
   ```
4. **Deploy**: `npx wrangler deploy`. Then `curl https://<your domain>/v1/health` should return `{"ok":true,"v":1}`.
5. **App side**: point the app's push relay address at your domain (the app registers there and gives that address, with
   the ticket, to the computer).

**Rotating the ticket key**: set `TICKET_KEYS` to `"1:<old>,2:<new>"` and `TICKET_KID` to `2`, then deploy — new tickets
use the new key, old ones still decrypt. After 30 days (all old tickets expired) remove `1:`. If a key leaks, replace it
outright: all old tickets become invalid and phones re-register automatically the next time they connect to the computer.

**Limits** (Cloudflare free plan): 100,000 Workers requests per day per account (shared by all Workers); one push = one
request; beyond that the rest of the day's requests fail — nothing is charged. 10 ms CPU per request (signature check +
ticket decryption + JWT are well below that).

## Step 0: confirm the Worker can reach APNs

APNs only accepts HTTP/2, and which protocol Workers' `fetch` subrequests use isn't clearly documented; `wrangler dev`
locally definitely can't connect. So **test once with a real device after deploying**:

1. Deploy as above (a throwaway name such as `name = "gtree-push-test"` is fine; `wrangler delete` afterwards).
2. Get a sandbox device token on a real device (app signed with a development profile).
3. Run the probe (generates a temporary computer key, registers, pushes once):
   ```sh
   node tools/probe.ts https://<your domain> <device token hex> development zh
   ```
4. Results:
   - `push: 200 {"ok":true}` and the phone shows the notification → it works;
   - `push: 502 {"err":"apns","status":0}` → the Worker can't reach APNs at all (likely HTTP/1.1 rejected or connection
     failure). Change only `sendToApns` in `src/apns.ts` (e.g. speak HTTP/2 yourself over `connect()` from
     `cloudflare:sockets`, which must negotiate ALPN `h2`); leave `buildApnsRequest` and the rest alone;
   - `502 {"status":403}` → bad JWT (wrong key id / team id / `.p8`); `410 gone` → token and environment don't match (a
     sandbox token needs `development`).

## Development

```sh
npm install          # only typescript and @types/node (for type checking); tests don't need them
npm test             # node --test, offline: tickets, signatures, expiry, rate limits, JWT, APNs request format (fake fetch)
npm run typecheck
npm run vectors      # regenerate test/vectors.json (values are fixed; rarely needed)
```

`test/vectors.json` holds fixed vectors shared with the desktop side (`crates/gtree-remote/src/apns.rs`): ticket,
ciphertext of the push content, request body, computer signature. Tests on both sides check every item — if you change
the format, regenerate and make both pass. The app's decryption of push content is checked against the `e` vectors too.
