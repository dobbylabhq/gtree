# gtree 推送转发服务(push-relay)

gtree iOS App 的推送要经过 Apple 的 APNs,而发 APNs 要一把能给**这个 App 所有用户**推的 `.p8` 密钥 —— 不能发到每个人的电脑上。
所以中间放一个只做转发、**什么都不存**的服务:电脑把加密好的内容交给它,它转给 APNs。这个目录就是它,一个 Cloudflare Worker。

设计和取舍见 [docs/mobile-push-plan.md](../docs/mobile-push-plan.md)(第三、四、五节是协议和防滥用)。

## 它做什么、看得到什么

```
手机 ──① POST /v1/register {token, env, host, lang}──▶ 转发服务 ──▶ { ticket, exp }   (票:转发服务自己的密钥加密)
手机 ──② 票 + 推送密钥(经 gtree 的加密通道)──▶ 电脑
电脑 ──③ POST /v1/push {ticket, ts, collapse, e} + Ed25519 签名──▶ 转发服务 ──④ HTTP/2 + JWT──▶ APNs ──▶ 手机
```

- **不存东西**:没有 KV / D1 / Durable Object。设备令牌封在票里(AES-256-GCM,只有转发服务解得开),票由电脑保管。
- **只转发签过名的**:推送请求必须带电脑 Ed25519 私钥的签名,公钥是手机注册时封进票里的(配对时钉过指纹的那台电脑)。
- **内容端到端加密**:`e` 是电脑用手机给的推送密钥加密的(ChaCha20-Poly1305),转发服务和 Apple 只见密文。
- **锁屏文字固定**:锁屏上那句「有 agent 在等你」由转发服务按语言从固定表里取(`src/texts.ts`),电脑改不了。
- **不留日志**:代码里不打印令牌、票、密文、IP;`wrangler.toml` 关掉了 observability。只在 APNs 出错时打一行「状态码 + Apple 给的原因」。
- **只往 Apple 发**:目的地址写死 `api.push.apple.com` / `api.sandbox.push.apple.com`。

### 接口

| 接口 | 请求 | 回答 |
|---|---|---|
| `POST /v1/register` | `{ "v": 1, "token": "<设备令牌 hex>", "env": "production\|development", "host": "<电脑 Ed25519 公钥 base64url>", "lang": "zh\|en\|ja" }` | `200 { ticket, exp }`;`400 { err }`(`bad_token` / `bad_env` / `bad_host` / `bad_lang` / `bad_request`);`413`;`415`(不是 `application/json`);`429` |
| `POST /v1/push` | 头 `X-Gtree-Sig: base64url(Ed25519(电脑私钥, "gtree-push v1\n" ‖ 请求体原字节))`;体 `{ "v": 1, "ticket", "ts": <unix 秒>, "collapse"?: "<≤64 个 [A-Za-z0-9_-]>", "e": "<base64url,解码后 28–2048 字节>" }` | `200 { ok: true }`;`401`(`bad_ticket` / `bad_sig` / `stale`:时间差 > 5 分钟);`410`(`expired` 票过期 / `gone` 设备令牌作废)—— 电脑收到 410 就删掉这张票;`429`;`502 { err: "apns", status }`(APNs 出错,`status: 0` = 没连上) |
| `GET /v1/health` | | `200 { ok: true, v: 1 }` |

票的有效期 30 天。限流(每个 Worker 实例内存里计数,不精确,挡得住单个来源猛刷):注册每 IP 每小时 10 次;推送每张票每小时 60 条、每天 300 条;
推送请求验不过的,每 IP 每小时 30 次后直接 429。可选再配 Rate Limiting 绑定(见 `wrangler.toml`)。

APNs 请求:`POST /3/device/<令牌>`,头 `authorization: bearer <JWT ES256>`、`apns-topic`、`apns-push-type: alert`、`apns-priority: 10`、
`apns-expiration: 现在+1 小时`、`apns-collapse-id`;体 `{ aps: { alert: { title, body }, sound, mutable-content: 1, thread-id }, g: { v: 1, e } }`。
JWT 的 `iat` 按 30 分钟取整(Apple 要求 20–60 分钟换一次)。

## 自己部署(自建)

**先说限制**:APNs 的 `.p8` 只能给签发它的那个团队的 App 推。**App Store 里的 gtree(`com.dobbylab.gtree`)只能用 DobbyLab 部署的
`push.dobbylab.com`** —— 你没有那把钥匙。自建只对**你自己签名打包的 App**(你的 bundle id + 你团队的 APNs 密钥)有用,
比如团队版自己出的 App 构建。gtree 电脑端不用改设置:手机注册时告诉电脑「我的票是哪个转发服务签的」,电脑就往那里发。

要的东西:Cloudflare 账号(免费计划就行,见下面的额度)、Apple 开发者账号、Node ≥ 22.18。

1. **Apple 后台**(Certificates, Identifiers & Profiles):
   - 给你的 App ID 打开 Push Notifications,重新生成描述文件;App 的 entitlements 里要有 `aps-environment`。
   - Keys → 新建一把勾选 Apple Push Notifications service (APNs) 的钥匙。能选的话限定到你的 bundle id(topic-specific),
     sandbox / production 可以各建一把。`.p8` **只能下载一次**,下载后离线备份一份。记下钥匙 id 和团队 id。
2. **配置**:改 `wrangler.toml` 里的 `APNS_TEAM_ID`、`APNS_TOPIC`(你的 bundle id),需要自定义域名就打开 `routes`。
3. **密钥**(都放 secret,别写进文件 / 提交到 git):
   ```sh
   npm install
   # 票密钥:32 字节随机数,base64url
   node -e 'console.log("1:" + require("crypto").randomBytes(32).toString("base64url"))' | npx wrangler secret put TICKET_KEYS
   echo -n '<钥匙 id>' | npx wrangler secret put APNS_KEY_ID
   npx wrangler secret put APNS_KEY_P8 < AuthKey_XXXXXXXXXX.p8
   # 可选:sandbox 单独一把
   # echo -n '<id>' | npx wrangler secret put APNS_SANDBOX_KEY_ID
   # npx wrangler secret put APNS_SANDBOX_KEY_P8 < AuthKey_YYYYYYYYYY.p8
   ```
4. **部署**:`npx wrangler deploy`。然后 `curl https://<你的域名>/v1/health` 应回 `{"ok":true,"v":1}`。
5. **App 侧**:App 里「推送转发服务地址」指向你的域名(App 注册时用它,再把它连同票交给电脑)。

**轮换票密钥**:`TICKET_KEYS` 改成 `"1:<旧>,2:<新>"`、`TICKET_KID` 改成 `2` 再部署 —— 新票用新钥匙,旧票照常能解;
30 天后(旧票都过期了)把 `1:` 删掉。泄露了就直接换掉:旧票全部作废,手机下次连上电脑时会自动重新注册。

**额度**(免费计划,2026-12 查):每天 10 万次 Workers 请求(按账号,所有 Worker 共用),一次推送 = 1 次请求;超了当天剩下的请求失败,
不扣钱。每次请求 CPU 10ms(验签 + 解票 + JWT 远低于这个)。

## 第 0 步:先确认 Worker 能连上 APNs

APNs 只收 HTTP/2,而 Workers 的 `fetch` 子请求用什么协议官方没写(说法冲突,见方案第九节);`wrangler dev` 本地肯定连不上。
所以**部署后用真机实测一次**再往下做:

1. 按上面部署(可以先用一个测试名字,比如 `name = "gtree-push-test"`,测完 `wrangler delete`)。
2. 在真机上拿到 sandbox 的设备令牌(App 用 development 描述文件签名)。
3. 跑探针(临时生成一把电脑钥匙,注册 → 推一条):
   ```sh
   node tools/probe.ts https://<你的域名> <设备令牌 hex> development zh
   ```
4. 看结果:
   - `push: 200 {"ok":true}` 且手机收到「有 agent 在等你」→ 通了;
   - `push: 502 {"err":"apns","status":0}` → Worker 根本没连上 APNs(很可能是 HTTP/1.1 被拒或连接失败)。要换发送方式:
     只改 `src/apns.ts` 的 `sendToApns`(比如用 `cloudflare:sockets` 的 `connect()` 自己说 HTTP/2,需要能协商 ALPN `h2`),
     请求的拼法 `buildApnsRequest` 和其余逻辑不动;
   - `502 {"status":403}` → JWT 不对(钥匙 id / 团队 id / `.p8` 配错);`410 gone` → 令牌和环境对不上(sandbox 令牌要配 development)。

## 开发

```sh
npm install          # 只有 typescript 和 @types/node(类型检查用),测试不需要
npm test             # node --test,离线跑:票、签名、过期、限流、JWT、APNs 请求格式(fetch 换成假的)
npm run typecheck
npm run vectors      # 重新生成 test/vectors.json(值固定,一般不用重跑)
```

`test/vectors.json` 是和电脑端(`crates/gtree-remote/src/apns.rs`)共用的固定向量:票、推送内容的密文、请求体、电脑签名。
两边的测试都逐项核对 —— 改了格式要重新生成并让两边一起过。App 侧解推送内容也照 `e` 的那组向量对拍。
