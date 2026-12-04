# gtree 推送转发服务(push-relay)

> English: [README.md](README.md)

gtree iOS App 的推送要经过 Apple 的 APNs,而往 APNs 发推送需要一把能给**这个 App 所有用户**推送的 `.p8` 密钥 —— 不能发到每个人的
电脑上。所以中间放一个只转发、**什么都不存**的服务:电脑把加密好的内容交给它,它转给 APNs。这个目录就是它,一个 Cloudflare Worker。

## 它做什么、看得到什么

```
手机 ──① POST /v1/register {token, env, host, lang}──▶ 转发服务 ──▶ { ticket, exp }   (票用转发服务自己的密钥加密)
手机 ──② 票 + 推送密钥(经 gtree 的加密通道)──▶ 电脑
电脑 ──③ POST /v1/push {ticket, ts, collapse, e} + Ed25519 签名──▶ 转发服务 ──④ HTTP/2 + JWT──▶ APNs ──▶ 手机
```

- **不存东西**:没有 KV / D1 / Durable Objects。设备令牌封在票里(AES-256-GCM,只有转发服务能解开),票由电脑保管。
- **只转发签过名的请求**:推送请求必须带电脑 Ed25519 私钥的签名;公钥是手机注册时封进票里的(配对时钉过指纹的那台电脑)。
- **内容端到端加密**:`e` 由电脑用手机提供的推送密钥加密(ChaCha20-Poly1305);转发服务和 Apple 只看到密文。
- **锁屏文字固定**:「有 agent 在等你」这句由转发服务按语言从固定表里取(`src/texts.ts`),电脑改不了。
- **不留日志**:从不打印令牌、票、密文和 IP;`wrangler.toml` 关掉了 observability。只有 APNs 出错时记一行:状态码 + Apple 给的原因。
- **只和 Apple 通信**:目的地址写死为 `api.push.apple.com` / `api.sandbox.push.apple.com`。

### 接口

| 接口 | 请求 | 响应 |
|---|---|---|
| `POST /v1/register` | `{ "v": 1, "token": "<设备令牌 hex>", "env": "production\|development", "host": "<电脑 Ed25519 公钥,base64url>", "lang": "zh\|en\|ja" }` | `200 { ticket, exp }`;`400 { err }`(`bad_token` / `bad_env` / `bad_host` / `bad_lang` / `bad_request`);`413`;`415`(不是 `application/json`);`429` |
| `POST /v1/push` | 头 `X-Gtree-Sig: base64url(Ed25519(电脑私钥, "gtree-push v1\n" ‖ 请求体原始字节))`;体 `{ "v": 1, "ticket", "ts": <unix 秒>, "collapse"?: "<≤64 个 [A-Za-z0-9_-]>", "e": "<base64url,解码后 28–2048 字节>" }` | `200 { ok: true }`;`401`(`bad_ticket` / `bad_sig` / `stale`:时间差 > 5 分钟);`410`(`expired` 票过期 / `gone` 设备令牌失效)—— 电脑收到 410 就删掉这张票;`429`;`502 { err: "apns", status }`(APNs 出错,`status: 0` = 没连上) |
| `GET /v1/health` | | `200 { ok: true, v: 1 }` |

票有效期 30 天。限流(每个 Worker 实例在内存里计数,不精确,但足以挡住单一来源猛刷):注册每 IP 每小时 10 次;推送每张票每小时 60 条、
每天 300 条;同一 IP 每小时验签失败 30 次后直接 429。可选再加一个 Rate Limiting 绑定(见 `wrangler.toml`)。

APNs 请求:`POST /3/device/<令牌>`,头 `authorization: bearer <JWT ES256>`、`apns-topic`、`apns-push-type: alert`、`apns-priority: 10`、
`apns-expiration: 现在 + 1 小时`、`apns-collapse-id`;体 `{ aps: { alert: { title, body }, sound, mutable-content: 1, thread-id }, g: { v: 1, e } }`。
JWT 的 `iat` 按 30 分钟取整(Apple 要求每 20–60 分钟换一次)。

## 自建

**先说限制**:APNs 的 `.p8` 只能给签发它的团队的 App 推送。**App Store 上的 gtree(`com.dobbylab.gtree`)只能用 DobbyLab 的
`push.dobbylab.com`** —— 你没有那把密钥。自建只对**你自己签名的 App**(你的 bundle id + 你团队的 APNs 密钥)有用。gtree 桌面端
不用设置:手机注册时会告诉电脑是哪个转发服务签的票,电脑就往那里发。

需要:Cloudflare 账号(免费计划就够,额度见下文)、Apple 开发者账号、Node ≥ 22.18。

1. **Apple 开发者后台**(Certificates, Identifiers & Profiles):
   - 给你的 App ID 打开 Push Notifications 并重新生成描述文件;App 的 entitlements 里要有 `aps-environment`。
   - Keys → 新建一把勾选 Apple Push Notifications service (APNs) 的密钥。能选的话限定到你的 bundle id(topic-specific);
     sandbox / production 可以各建一把。`.p8` **只能下载一次** —— 离线备份一份。记下密钥 id 和团队 id。
2. **配置**:在 `wrangler.toml` 里设 `APNS_TEAM_ID` 和 `APNS_TOPIC`(你的 bundle id);要自定义域名就打开 `routes`。
3. **密钥**(都用 secret —— 不写进文件、不进 git):
   ```sh
   npm install
   # 票密钥:32 字节随机数,base64url
   node -e 'console.log("1:" + require("crypto").randomBytes(32).toString("base64url"))' | npx wrangler secret put TICKET_KEYS
   echo -n '<密钥 id>' | npx wrangler secret put APNS_KEY_ID
   npx wrangler secret put APNS_KEY_P8 < AuthKey_XXXXXXXXXX.p8
   # 可选:sandbox 单独一把
   # echo -n '<id>' | npx wrangler secret put APNS_SANDBOX_KEY_ID
   # npx wrangler secret put APNS_SANDBOX_KEY_P8 < AuthKey_YYYYYYYYYY.p8
   ```
4. **部署**:`npx wrangler deploy`。之后 `curl https://<你的域名>/v1/health` 应返回 `{"ok":true,"v":1}`。
5. **App 侧**:把 App 的推送转发地址指向你的域名(App 在那里注册,并把这个地址连同票交给电脑)。

**轮换票密钥**:把 `TICKET_KEYS` 设成 `"1:<旧>,2:<新>"`、`TICKET_KID` 设成 `2` 后部署 —— 新票用新密钥,旧票仍能解。30 天后
(旧票全部过期)删掉 `1:`。密钥泄露时直接替换:所有旧票失效,手机下次连上电脑时会自动重新注册。

**额度**(Cloudflare 免费计划):每个账号每天 10 万次 Workers 请求(所有 Worker 共用);一次推送 = 一次请求;超出后当天剩下的请求失败
—— 不会扣费。每次请求 10 ms CPU(验签 + 解票 + JWT 远低于此)。

## 第 0 步:确认 Worker 能连上 APNs

APNs 只收 HTTP/2,而 Workers 的 `fetch` 子请求用哪个协议文档里没写清楚;本地 `wrangler dev` 肯定连不上。所以**部署后用真机测一次**:

1. 按上文部署(可以用一次性的名字,如 `name = "gtree-push-test"`,测完 `wrangler delete`)。
2. 在真机上拿一个 sandbox 设备令牌(App 用开发描述文件签名)。
3. 运行探针(生成一把临时的电脑密钥,注册,推一次):
   ```sh
   node tools/probe.ts https://<你的域名> <设备令牌 hex> development zh
   ```
4. 结果:
   - `push: 200 {"ok":true}` 且手机弹出通知 → 能用;
   - `push: 502 {"err":"apns","status":0}` → Worker 根本连不上 APNs(多半是 HTTP/1.1 被拒或连接失败)。只改 `src/apns.ts` 里的
     `sendToApns`(比如用 `cloudflare:sockets` 的 `connect()` 自己讲 HTTP/2,必须协商 ALPN `h2`);`buildApnsRequest` 和其余部分别动;
   - `502 {"status":403}` → JWT 不对(密钥 id / 团队 id / `.p8` 错了);`410 gone` → 令牌和环境不匹配(sandbox 令牌要用 `development`)。

## 开发

```sh
npm install          # 只有 typescript 和 @types/node(类型检查用);测试不需要
npm test             # node --test,离线:票、签名、过期、限流、JWT、APNs 请求格式(假 fetch)
npm run typecheck
npm run vectors      # 重新生成 test/vectors.json(值是固定的,很少需要)
```

`test/vectors.json` 是和桌面端(`crates/gtree-remote/src/apns.rs`)共用的固定向量:票、推送内容的密文、请求体、电脑签名。两边的测试
逐项核对 —— 改了格式就重新生成,让两边都通过。App 解密推送内容也用其中的 `e` 向量核对。
