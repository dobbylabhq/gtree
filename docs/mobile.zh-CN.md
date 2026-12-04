# 手机远程访问

> English: [mobile.md](mobile.md)

目标:人不在电脑前,也能在半分钟内处理完所有「在等你」的事;需要时像在电脑前一样直接操作终端。
本文讲架构、安全模型、体验准则,以及手机端怎么构建和测试。

代码位置:

| 部分 | 路径 |
|---|---|
| 手机 App(网页 + iOS 同一份代码,nsh 框架上的 TSX) | `mobile/prototype/` |
| App 自带的 Rust 模块(钥匙串、Bonjour) | `mobile/prototype/native` |
| 终端页(跑在 WebView / iframe 里) | `mobile/prototype/term-web/` |
| 桌面服务(HTTP/WS + 协议,不依赖 GPUI) | `crates/gtree-remote` |
| 桌面胶水层(agent 状态、终端、diff → 服务) | `crates/gtree-ui/src/remote.rs`、`crates/gtree-ui/src/remote/` |
| mDNS 注册 | `crates/gtree-dnssd`(系统 `dns_sd`) |
| 中继 | 独立公开仓库 `dobbylabhq/gtree-relay`(Cloudflare Workers) |
| iOS App 的推送转发服务 | `push-relay/` |

## 产品定位

别的手机端是把终端一个个搬到手机上。gtree 手机端是**整个 agent 团队的调度台**,用的是只有 gtree 知道的东西:

- agent 之间的关系(账本、看 / 问 / 委派、「A 和 B 在改同一个文件」);
- 来自 hook 和会话记录的精确状态:「等你」卡片直接写清要你决定什么,并给出按钮;
- 但**终端始终能完整操作** —— 调度台是加法,不是替代。

## 架构决定

**第一原则:中继能少用就少用。** 经中继的每个来回都慢(部分地区 200–500 ms),还消耗用户自己的中继额度。
能直连就直连,能在手机本地做的不跑来回,只发变化、按需发、合批发。

| 决定 | 内容 | 理由 |
|---|---|---|
| 会话只有一个 | 手机接的就是电脑上已经开着的那个 PTY,绝不自己另起进程 | 电脑是唯一事实来源 |
| 终端尺寸 | **默认归电脑**,手机把电脑尺寸的画面缩放到自己的宽度;只有点了「用手机尺寸」才接管(见[终端尺寸归谁](#终端尺寸归谁)) | 一个 PTY 只有一个尺寸,手机看一眼不该把电脑上的终端缩小 |
| App 框架 | nsh(TSX 界面,Rust 核心):一份代码出 iOS / Android / 网页 | 原生控件和手感 |
| 终端状态 | 电脑上的 alacritty 是唯一的终端模拟器,它把输出切成定稿的行(按块)+ 实时屏幕 | 只模拟一次,手机只负责画 |
| 手机上的终端 | 「终端时间线」:底部是实时屏幕(xterm.js),上方是历史,按块拉取、按指纹缓存 | 原生滚动;只有实时区需要推送 |
| 手机上的 agent | Claude Code 默认打开**对话视图**(读会话记录),原始终端是二级入口;Codex、Antigravity 打开终端页 | 全屏模式的 Claude Code 不留回滚;另外两家没有 gtree 读取的会话记录 |
| 连接 | 局域网、Tailscale、中继可以同时开,由手机选路 | 公司 Wi-Fi 常有客户端隔离 |
| 中继 | 电脑主动用 WSS 连出去;通用隧道(HTTP / SSE / WS,按 `sha256(路由令牌)` 转发);跑在 Cloudflare Workers 免费计划上(Durable Objects + WebSocket 休眠),超额只报错、不扣费。每个用户可以自己部署,团队可以共用一个 | 不用端口转发 |
| 加密 | 端到端:X25519 + HKDF + ChaCha20-Poly1305,由连接码参与认证;中继只看得到密文 | 手机拿到的是一个 shell |
| 网页从哪来 | 绝不经共享中继的同一个源、由任意一台电脑下发(见[中继托管手机网页](#中继托管手机网页)) | 经隧道下发的页面能偷走别的用户的秘密 |
| WebRTC 打洞 | 不做;传输层是接口,以后能加 | 复杂度和实测收益不成比例 |
| 图片 | 电脑先按手机宽度缩好;放大超过屏幕分辨率才取原图;手机缓存 | 经中继时首屏要快 |
| 范围 | 只能操作 gtree 里开的终端;外部终端里的会话只显示状态 | 那些 PTY 不在 gtree 手里 |
| 界面语言 | en / ja / zh,文字在 `mobile/prototype/i18n/<区域>.ts`(一个接口 + 三个 const,`t().<区域>.<字段>`)。语言 = 设置里选的 > 手机系统语言 > 电脑的 `lang` > 英文。终端 iframe 用 `term-web/src/i18n.ts`(`termT()`),由外层发 `{t:"lang"}` 消息切换 | 漏翻译会在类型检查时报错,而不是悄悄回退英文 |

安全底线:每台手机单独配对,能在电脑上单独移除;重新生成连接码使所有手机失效;有手机连着时电脑上明确标出。

## 路线:局域网、Tailscale、中继

设置 → 远程控制里有三个独立开关(偏好 `remote_routes`,逗号分隔;旧版的单选偏好会自动迁移)。

- **局域网**:只监听局域网 IP(从不监听公网网卡)。后台每 10 秒检查一次局域网地址,变了(换 Wi-Fi / DHCP)就重新绑定。
- **Tailscale**:电脑**只通过读取已有网卡**来认出自己的 Tailscale 地址。gtree 从不执行别的 App 包里的程序,也从不替用户启动或连接
  Tailscale。绑定失败时其余路线照常启动。
- **中继**:任何讲同一套隧道协议的中继都行(地址 + 密钥)。开着时隧道一直连着;空闲时只有 WebSocket 心跳,由 Cloudflare 自动应答、
  不唤醒中继。

### 电脑身份

`~/.gtree/remote-host-key`(Ed25519 种子,权限 600;换连接码不变)。每个 `state` 帧带 `host: {key, sig}`,
`sig = Ed25519("gtree-host-sig v1" ‖ msg1 ‖ msg2)`,签的是这一次握手。指纹 = `SHA256("gtree-host-id" ‖ 公钥)` 前 16 字节(十六进制)。
手机钉住指纹(链接里的 `h=`;老链接在第一次连上时记下),之后每条路线都必须验得过、对得上;**钉了指纹的电脑不签名也算失败**(不许降级)。

### 配对链接(v2)

由 `gtree-ui/src/remote.rs`(`links`)生成,`mobile/prototype/remote/link.ts` 解析,两边都有测试。

- App:`gtree://pair?k=<连接码>&v=2&h=<指纹>&lan=<ip:端口>&ts=<ip:端口>&relay=<中继主机>` —— 系统相机扫码直接打开 App;
  自定义 scheme 不经过任何服务器。
- 网页:`<页面>#k=<连接码>&v=2&h=…&lan=…&ts=…&relay=…`(页面 = 中继 > 局域网 > Tailscale)。秘密都在 `#` 后面,不会进服务器日志。
- 中继是 https 时只写主机名;手机由连接码算出路由令牌(`routeToken`,与 `tunnel::route_token` 一致),拼出 `https://<主机>/c/<令牌>`。
- 旧格式的链接仍然认。链接里的地址只是线索,每次连接照样要过连接码认证的握手、电脑签名和设备签名。

电脑上的二维码默认是 App 链接,可切换成网页链接(给没装 App 的手机)。「复制」给的是网页链接;App 里「粘贴连接地址」也认它。

### 手机选路

纯函数在 `remote/route.ts`(`node remote/route.test.mjs`);对假电脑跑完整握手的测试是 `node remote/route-race.test.mjs`。

- `planAttempts`:直连路线(局域网、Tailscale)同时发起;中继晚 `RELAY_DELAY_MS = 400` 毫秒(只有中继时立即发起)。https 页面跳过 http 路线。
- 最先完成「握手 + 第一帧带有效电脑签名的 `state`」的路线胜出,其余放弃。单条路线报「连接码不对」不算数(重新分配的局域网 IP 可能是别人的电脑)。
  全部失败时按优先级报原因:版本 > 连接码 > 不是那台电脑 > 连不到(`pickFailure`)。
- 走中继时,`probeDirect()` 每 30 秒以及回到前台时试直连;成功就无缝切换:新通道建好,事件 / 终端 / 对话在新通道上重新订阅
  (对话从游标续上,终端 `init` 标 `resume`,没变的块和滚动位置保留),再关旧通道。
- 当前通道断了,立即重试所有路线,之后按 1、2、4、8、15 秒退避。连接状态**只有一份**:终端页和对话页从不自己重连。
- 回到前台(App 的 `lifecycle()` / 网页的 visibility):离开 ≥ 20 秒 → 换新通道;否则在当前通道上做 1.5 秒的快速探活。
  确认连通之前回答按钮保持禁用(`source.linkOk`)。
- 顶部细条显示「直连 · 局域网」「经中继」「已切到直连」;断开时显示原因,点开看每条路线各自的诊断。

**连不上的原因**(`remote/diagnose.ts`,`reasonOf`):第二次失败起,手机探测 `<基址>/healthz` 并把结果翻成人话 —— 手机没网、找不到电脑、
手机上的 Tailscale 没开、连不上中继、电脑没连上中继(502 + `x-relay-tunnel-offline`)、电脑回应太慢(504)、电脑在线但加密没建起来(200)。

### 局域网发现(mDNS / Bonjour)

- **电脑**:开着局域网路线时,在局域网网卡上注册 `_gtree._tcp`(`gtree-remote/src/mdns.rs` → `crates/gtree-dnssd`;系统 `dns_sd`,
  不要额外权限)。**实例名 = `HMAC-SHA256(连接码, "gtree-mdns v1")` 前 8 字节(十六进制),TXT 只有 `v=1`** —— 没有电脑名、没有连接码,
  只有配过对的手机认得出。连接码、路线或地址变化时重新注册,在后台线程里做。`GTREE_MDNS=0` 关闭,`GTREE_MDNS_LOCAL=1` 只在本机可见(测试用)。
- **手机(仅 App)**:`Bonjour.browse`(dns_sd 浏览 + 解析,不需要多播授权;`NSBonjourServices: ["_gtree._tcp"]`)。只在这些时候浏览:
  一轮重连失败后(15 秒最多一次)、回到前台且没有直连时(10 秒)、走中继期间(每 2 分钟)。最多接受 4 个私有 IPv4 地址
  (`mdns.ts::routesFromFound`),只作为本轮的候选线索。网页版跳过这一步。
- **暴露面**:局域网里的人能看到某台机器开着 gtree 远程访问、端口、一个 16 位十六进制标记,以及 SRV 指向的 `<主机名>.local`
  (macOS 本来就在应答)。看不到电脑名、连接码或任何凭据。标记在换连接码前不变,所以同一台机器换个网络也认得出 —— 但主机名本来就认得出。
  冒充标记只会得到一条握手不过的路线。手机从不广播任何东西。
- **测试**:两边共用的向量 `remote/mdns-vectors.json`(用 `GTREE_MDNS_VECTORS_OUT=<路径> cargo test -p gtree-remote mdns::tests::固定向量`
  重新生成)、`node remote/mdns.test.mjs`、`route-race.test.mjs` 里的发现用例,以及 `cargo test -p gtree-dnssd`(本机注册 → 浏览 → 注销)。

## 配对与设备身份

只有连接码不够:每台手机还要在电脑上被允许一次。

- 连接码对、设备还没被允许 → `403 {"error":"device_pending"}`。电脑上提示「有一台新手机想连接:<名字> · 经<局域网 / Tailscale / 中继>,允许吗?」
  (2 分钟后作废)。拒绝 → `403 device_denied`(同一个 id 10 分钟内不再提示)。全局限流:10 分钟内最多 3 次新提示,否则 `403 device_limited`;
  同时待确认的最多 3 个。
- 允许过的设备存在 `~/.gtree/remote-devices.json`(权限 600),**30 天没用自动失效**。设置里列出这些设备,移除一个会立即断开它。
  重新生成连接码清空所有设备。
- **设备密钥**:每台手机有一把 Ed25519 密钥 —— 浏览器支持时用存在 IndexedDB 里、不可导出的 WebCrypto 密钥,否则存种子(`gtree.device.seed`)
  用 noble 签名;iOS App 里种子存在钥匙串。设备 id = `SHA256("gtree-device-id" ‖ 公钥)` 前 16 字节(十六进制)。`hello` 帧带 `key`、`sig`、`ns`,
  `sig = Ed25519("gtree-device-sig v1" ‖ msg1 ‖ msg2 ‖ device)`;签名不对就以 `bad_signature` 断开。
  旧版的随机 id 会一次性绑定到新密钥,已配对的手机不用重新配对;30 天过渡期后,不签名的手机收到 `phone_too_old`。
- **校验码**(用来区分你的手机和另一个拿着连接码的人):两边各自算 `SHA256("gtree-pair-check v2" ‖ k_conf ‖ msg1 ‖ msg2 ‖ Ns)`,
  取前 4 字节 mod 10000。手机的随机数先在 msg1 里以 `Np = SHA256("gtree-sas-commit" ‖ Ns)` 承诺,在 `hello` 里再亮出,所以中间人挑不出撞码的值。
  显示在电脑的提示和手机的等待页上。
- 代码:电脑 `gtree-remote/src/ident.rs`、`devices.rs`;手机 `remote/ident.ts`、`device.ts`。向量 `remote/ident-vectors.json`
  (`GTREE_IDENT_VECTORS_OUT=<路径> cargo test -p gtree-remote ident::tests::固定向量`),由 `node remote/ident.test.mjs` 核对。
- 每个设备行有一个「能从这台手机新开任务」的开关(`Device::no_task`,默认开)。

## 端到端加密

- 目标:中继(以及 Cloudflare)既看不到内容也冒充不了任何一方;**连接码从不在网络上传输**。
- 每台手机一条 WebSocket:`…/__e2e__`(`wss://<中继>/c/<路由令牌>/__e2e__` 或 `ws://<地址>/__e2e__`)。所有接口请求和 WebSocket 都复用在里面;
  电脑解密后交给同一套处理函数。
- 握手:手机发 `{X25519 公钥 P, 随机数 Np}`,电脑回 `{D, Nd}`。双方算
  `HKDF-SHA256(ikm = X25519(..), salt = SHA256("gtree-e2e-salt" ‖ 连接码), info = "gtree-e2e v1" ‖ P ‖ D ‖ Np ‖ Nd)`,得到每个方向一把数据密钥
  + 一把确认密钥;各自发送 `HMAC(确认密钥, 角色 ‖ 握手记录)`。没有连接码就算不出密钥;临时密钥提供前向保密。
- 帧:ChaCha20-Poly1305,每个方向一个 64 位计数器做 nonce;乱序或重放的帧直接关闭通道。
  帧内 JSON:`{t:"req",id,method,path,headers,body}` → `{t:"res",id,status,headers}` + `{t:"chunk",id,b}` + `{t:"end",id}`;
  `{t:"wsopen",id,path}` / `{t:"ws",id,d}` / `{t:"wsclose",id}`。设备 id 和名字放在握手后的第一帧(从不进网址)。
- 每条路线都**拒绝明文 `/api/*`**(`403 e2e_required`),只剩 `/healthz` 和静态文件。
- 手机端加密库:`@noble/curves`、`@noble/ciphers`、`@noble/hashes`(纯 JS;没有 `crypto.subtle` 的局域网 http 页面也能用)。

**优先级**(`gtree-remote/src/server/outq.rs`):高 = 通道里的 WS 帧(终端、事件)、设备状态、错误;低 = HTTP 回应,切成 ≤ 32 KB 的块、
按请求轮流发,每轮最多 256 KB 就回去读输入。打开一张大图不会拖慢终端回显或回答。

**协议版本**:握手后手机发 `{t:"hello", device, name, proto, min}`,电脑回 `{t:"state", …, proto, min}`(`e2e::PROTO` / `e2e.ts` 的 `PROTO`;
目前是 4:带签名的 state、路线、合并握手)。手机比电脑的 `min` 旧 → `phone_too_old`(「重新扫码打开最新的页面」);电脑比手机的 `min` 旧 →
手机停止重试并请你升级 gtree。帧或接口含义变了就加 `PROTO`;只有必须要求对方是新版时才加 `MIN_PEER_PROTO`。只加字段两者都不用动。

**合并握手**(proto 4):`state` = `{t:"state", state, proto, min, check?, host?, routes?, hello?, agents?, asig?}`。
`routes`(`[{kind, base}]`)**只在设备被允许后**才带。`hello` 和一份 `agents` 快照一起捎上,事件连接以 `?have=<asig>` 打开,同一份快照不重复推送。
连上一共 2 个来回。

### 中继托管手机网页

在共享中继上,如果让每台电脑经隧道在同一个源下各自下发网页,谁都能下发恶意页面、读走别的手机存的秘密。所以:

- 中继在根路径提供**一份固定构建**(中继仓库里的 `scripts/sync-page.sh <gtree 仓库>` 调本仓库的 `build-mobile-web.sh`),带 CSP 头。
- `/c/<令牌>/__e2e__` 和 `/c/<令牌>/healthz` 转给电脑;`/c/<令牌>/…` 下其他 GET 重定向到 `/?r=<令牌>`(旧二维码和主屏幕图标照样能用);其余一律 404。
- 电脑(`tunnel.rs`)读中继 `/healthz` 的 `pages` 字段;≥ 1 时二维码是 `https://<中继>/?r=<路由令牌>#k=<连接码>`(`tunnel::hosted_page_url`),
  隧道只把 `/healthz` 和 `/__e2e__` 转给本机服务。旧的自建中继保持旧格式 `/c/<令牌>/#k=…`,设置里会建议更新。
- 局域网 / Tailscale 下网页由电脑自己提供。

## 电脑接口(在加密通道里)

JSON;时间是 unix 秒。

| 接口 | 用途 |
|---|---|
| `GET /api/hello` | `{ name, version, lang }`(proto 4 起并进 `state`) |
| `GET /api/agents` | 项目 / worktree / agent:`id`(会话 id)、`tab`、`agent`、`phase`(`idle` / `working` / `tool` / `waiting` / `error`)、`detail`、`prompt`、`updated_at`、`waiting?: { kind: "permission"/"question"/"idle", text, command?, options?, fp? }`;另有 `delegates[]`、`starters[]`,以及每条 worktree 的 `main` / `active_at` |
| `WS /api/events` | 有变化就推 `{ t: "agents", … }`;15 秒 ping 一次 |
| `POST /api/answer` | `{ tab, key, fp }`:在那个终端里按选项键(`"1"`…`"9"` / `"esc"`)。数字键必须原样带回 `waiting.fp`;电脑重读屏幕,不一致回 `409 prompt_changed`,缺 `fp` 回 `400 missing_fp`,不是 gtree 终端回 `409 not_embedded` |
| `POST /api/delegate` | `{ id, approve }`:处理委派卡片;已在别处处理过回 `409 gone` |
| `POST /api/task` | `{ path, agent, prompt, rid }` → `{ tab }`:新开任务(见下文) |
| `WS /api/tl/<tab>` | 终端时间线 |
| `WS /api/convo/<tab>?sid=&epoch=&off=` | 对话视图 |
| `GET /api/file?tab=&path=&w=<像素>` | 终端里点到的图片路径(相对那个终端的目录),按 `w` 缩小 |
| `GET /api/image?path=&file=&rev=old\|new&w=<像素>` | worktree 里的图片(`new` = 工作区,`old` = HEAD),按 `w` 缩小 |
| `GET` / `POST /api/push` | 推送:取电脑的 VAPID 公钥和本设备状态 / 交上 Web Push 订阅或 `apns` 票据 |
| `WS /api/term/<tab>` | 旧的整屏终端同步,为兼容保留(手机用 `/api/tl`) |
| `/api/changes`、`/api/diff` | 预留;电脑目前回 `501 not_implemented` |

说明:

- `waiting.kind = "idle"`(一轮做完)在**全部**里显示为「做完了」,不进**等你**卡片堆。
- **授权选项从终端画面读**(`gtree_core::cc_prompt`,在 `gtree-ui/src/remote/prompt.rs` 里补全):真实的选项编号和原文、问句、`detail` 块、
  `truncated`,以及指纹 `fp`。认不出画面就没有选项,手机只给「去终端里回答」。手机把第 1 项显示成「允许」、以 No 开头的显示成「拒绝」、
  带 always allow 的显示成「以后这类都允许」(原文作为范围说明;高风险命令不给)。映射在手机的 `remote/map.ts`(`node remote/map.test.mjs`)。
- **委派卡片**:别的 agent 经 gtree 请求开标签 / 发话 / 叫停 / 让你确认。它们排进「等你」队列(id `d:<id>`),只有「拒绝 / 批准」;
  未验证的标琥珀、要长按;「这个项目总是允许」只能在电脑上点。批准走和电脑上同一个 `rpc_decide`,所有护栏照查,只生效一次。
- **从手机新开任务**(`api_task`,`RootView::remote_start_task`):`path` 必须正好是某个开着的项目的一条 worktree;agent(Claude Code、Codex 或
  Antigravity)必须已安装且能委派(即 `/api/agents` 的 `starters`)。走的是电脑上「⌘T 带一句话新开」的同一段代码,包括替你回答 Claude Code 的
  「信任这个目录」。`rid` 让重试幂等。错误:`403 task_disabled`、`404 no_worktree`、`422 no_agent` / `bad_prompt`、`501`(电脑太旧)、`503 failed`。
  手机界面(`pages/NewTask.tsx`,默认选哪条线由 `newtask.ts::pickDefault` 决定)会避开有 agent 在干活的线;你硬要选,就给一个琥珀提醒。

## 终端

### 终端时间线

手机上是一条和电脑一致的连续终端:底部**实时区**就是当前屏幕(光标、菜单、转圈;点一下弹键盘),往上滑无缝进入**历史**。

- 数据模型:一个会话是只追加的编号行序列。定稿行每 256 行一块;块不再变化,所以有指纹,手机永久缓存。先发一份很小的目录
  (行数、块指纹、锚点),滚动条一开始就是准的。
- 电脑(`gpui-term/src/timeline.rs`):自己另存一份只追加的定稿行(alacritty 没有「滚出去多少行」的计数,回滚满了下标还会整体挪),
  把软折行接回一行,手机按自己的宽度重新折;每个终端 3 万行(只有 shell 的标签 5000 行),超出时整块丢最老的。开着远程访问时所有内嵌终端都在收。
  `shown_from` 告诉手机哪些历史行此刻被拉回了变高的屏幕,避免显示两遍。
- 协议:`WS /api/tl/<tab>`(`gtree-remote/src/timeline.rs`,会话逻辑 `gtree-ui/src/remote/tl.rs`),JSON。跟随时每 125 ms 最多一条,
  安静后的第一个变化立刻发;往上翻时每秒一条 `more` 计数。输入按帧合并;翻历史完全在本地。
- 手机(`term-web/src/timeline.ts`):历史和 xterm 放在**同一个 WebView 的同一个原生滚动容器**里(两个滚动容器没法把一次滑动接过去)。
  xterm 回滚为 0,只占底部一屏;历史按块虚拟化。块缓存(`remote/term.ts`):内存 + Storage,LRU,上限 200 万字符。
- 全屏模式的 Claude Code 跑在备用屏里、不留回滚,所以时间线对它只有当前一屏 —— 完整历史看对话视图。gtree 不会为手机改 Claude Code 的渲染模式。
- 已知限制:同一个同步周期内「`clear` + 一模一样的输出」可能漏收;重连后滚动位置回到底部。
- 局域网实测:按键到回显中位数 12 ms。

### 终端尺寸归谁

- **默认归电脑。** `init` / `live` 带 `own`(默认 `false`)。手机显示电脑的列 × 行,缩放到自己的宽度;双指捏合最多放大 4 倍,可横向平移。
  顶部细条写「按电脑的尺寸显示 · 用手机尺寸」。
- **点「用手机尺寸」**后,手机发的尺寸带 `take`,电脑这时才改尺寸。电脑把终端按手机尺寸居中画、加细框,顶部提示「手机正在用这个终端 · 点这里收回」;
  标签名加「手机」后缀。
- **收回**:在电脑上点这个终端、在里面打字(⌘ 组合键不算)、把焦点切进来,或点提示条。手机上关掉开关、锁屏 / 切后台、断开或离开终端页都会放手;
  之后不会自动要回。
- 按终端分别算;改尺寸有防抖(由归属变化引起的两次改动至少间隔 800 ms)。`own` 按归属算(`Terminal::phone_owner`),不按当前网格尺寸算。
- 代码:状态机 `gpui-term/src/size_owner.rs`;`Terminal::{remote_resize, remote_release, desktop_claim, phone_owner}`;
  手机 `term-web/src/page.ts` + `remote/term.ts`(`node remote/term-size.test.mjs`)。

### 快捷键条

在键盘上方:Esc、Tab、⇧Tab(标「模式」:发 `ESC [ Z`,轮换 Claude Code 的权限模式)、方向键、Ctrl、^C、↩。↩ 和 ^C 固定在最右;
agent 在干活时 ^C 要长按。按钮都 `preventDefault`,不抢焦点。

## 对话视图

手机上看 Claude Code 的默认方式(`mobile/prototype/pages/Chat.tsx`,演示 `?demo=1&screen=chat`)。agent 照常在电脑终端里跑;手机做的一切
都是替你往那个终端里打字 —— 不另外托管 Claude、不多花 token,gtree 不夹在 Claude Code 和模型接口之间。

- 布局:你的话在右边;回答是完整的 Markdown;连续的思考 / 工具调用折成一张「工作日志」卡;选择题单独成卡;轮次分隔、打断、后台任务完成。
- 底部:状态条(在想 · N 秒 / 正在运行 X · N 秒 / 在等你授权)、「模式」(= ⇧Tab,显示从状态栏读回的当前模式)、「/ 命令」(`/compact`、`/clear`
  + 会话里的技能)、附图、发送 —— 干活时发送变成「长按停下」(= Esc),这时发的话由 Claude Code 排队。
- 手机上不做:换模型(`/model` 会改全局默认)、带菜单的命令、开新会话、diff、子 agent、回退 / 分叉。
- 数据:`gtree_core::convo` 按白名单解析会话记录(原始 API 请求、工具结果里的整份文件内容从不读取或发送);工具输出最多 6 行。
  协议(`gtree-remote/src/convo.rs`):`init` 带最近 3 轮(从文件末尾往回读),之后每 250 ms 合成一批 `ev`,往上翻用 `before` / `page`,
  `/clear` 时发 `reset`,状态变了发 `status`。重连从游标续上(会话 id、重写次数、偏移)。只推当前正在看的对话。
  刚开的标签还没有记录时回 `{t:"starting"}`,记录一出现就接上。
- 发话(`say`)走 `RootView::say_to_tab_with`(`views/say.rs`):只在 Claude Code 在跑、没停在提示上、输入框里没有你打了一半的字
  (暗淡的建议文字不算)时才发。被拒时显示「没送到 + 原因」。
- 图片:长边缩到 2048 px,按 96 KB 分块发送(`img`,≤ 8 MB,按文件头认格式),存到 `~/.gtree/uploads/<tab>/`,再以括号粘贴的方式把路径贴进去,
  Claude Code 会把它当成 `[Image #n]` 附件。

## 推送通知

- **推什么**:agent 开始等你授权 / 向你提问,或有委派卡片等你批准。「一轮做完」不推。每个(卡片, 开始等的时刻)只推一次;
  启动时已经在等的不补推;手机正开着「等你」页时不推(切后台时手机报 `{t:"vis",v:false}`;45 秒没有请求也算不在)。
- **内容**:只有标题(「<worktree> 在等你授权 / 在问你」「有委派等你批准」)、固定的「点开看详情」和卡片 id。**命令、问题原文、委派内容从不进推送**
  (会显示在锁屏上)—— 见 `gtree_remote::notify::payload`。点通知直接打开那张卡。
- **Web Push**:电脑用自己的 VAPID 密钥签名、用手机的密钥加密,直接发到 Apple / Google / Mozilla —— **不经中继**。浏览器只在 https 下允许推送,
  所以要用中继托管的页面;iPhone 上只有「添加到主屏幕」的页面才行(iOS 16.4+)。开关在手机「设置 → 推送」;电脑的设备列表显示「推送已开」,也能停掉。
- **iOS App**:App 收不了 Web Push。手机到推送转发服务(`push-relay/`,默认 `push.dobbylab.com`,可自建,见其 README)注册拿一张票,
  通过 `/api/push { apns }` 把票和推送密钥交给电脑。电脑加密同一份内容、用电脑身份签名后发给转发服务,由它转给 APNs。锁屏上只显示一句通用文字,
  详情由 App 解密。规则和 Web Push 相同(`notify.rs`),只是发送方式不同(`notify::Via`)。自建转发服务只对你自己签名的 App 有用(你的 bundle id + 你的 APNs 密钥)。

## iOS App

为什么做 App:从 `http://<局域网 IP>:<端口>` 打开的网页按来源存钥匙,IP 一变或清了 Safari 数据配对就丢;固定的 https 页面又访问不了 http 的局域网地址(混合内容)。
App 配对一次就记住。

阶段:

0. 能装上的 App:系统相机扫 `gtree://pair` 配对,用 nsh `lifecycle()` 处理前后台(App 和网页都走 `Remote.resume`),本地网络用途说明,
   bundle id `com.dobbylab.gtree`。—— 已完成
1. 多条路线同时开 + 自动选路(见上文)。—— 已完成
1b. 从手机新开任务(见上文)。—— 已完成
1c. 交互与性能 —— 已完成:每台电脑缓存一份 `/api/agents` 快照(`remote/snapshot.ts`),打开时立即画出来,标明是旧状态,连上之前回答按钮禁用;
   回答送达反馈(「正在送…」→「已送到」);Claude Code 打开对话视图;网页版按需加载终端页(`pages/lazy.tsx`)。
2. 原生外壳 —— 钥匙串和局域网发现已完成,Universal Link 已做准备:
   - App 自带的 Rust 模块:`nsh.json` 里 `"rust": "native"`,crate 在 `mobile/prototype/native`(`gtree/native` 导出 `Keychain`、`Bonjour`)。
     网页版把它编成 wasm 链进去,`available() == false`,TS 自动退回原来的做法。
   - **钥匙串**:连接配置(`gtree.remote`)、旧的设备 id(`gtree.device`)和设备密钥种子(`gtree.device.seed`)以
     `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` 存储,不同步到 iCloud;删掉重装 App 后仍在(不用重新配对)。升级后第一次启动从 Storage 迁移
     (写入 → 读回 → 比对 → 一致才删)。钥匙串读不了时用 Storage。规则是纯函数 `remote/secure.ts`(`node remote/secure.test.mjs`),接线在 `remote/secret.ts`。
     要彻底忘掉一台电脑,用设置里的「断开这台电脑」。
   - **Universal Link**(未启用):App 已经认 `https://<网站>/pair#k=…&v=2&h=…`(`link.ts`,参数和 `gtree://pair` 相同,全在 `#` 后面),
     但 nsh 的 `SceneDelegate` 还不转发 `NSUserActivityTypeBrowsingWeb`。AASA 文件只匹配 `/pair`。连接码必须留在 `#` 后面,绝不挪进路径或查询参数
     (那样会进访问日志、浏览历史和 `Referer`)。
3. 经转发服务推送 —— 电脑和服务端已完成,App 侧等 nsh 支持。
4. 上架 App Store(高风险批准用 Face ID、实时活动)—— 未开始。

### 构建

```bash
# App 自带 Rust 模块用的 nsh 源码(写 mobile/prototype/.cargo/config.toml,不提交)
scripts/mobile-native-setup.sh [nsh 仓库]          # 或设 NSH_SRC / NSH

# 网页版 → mobile/prototype/dist-web/gtree/(要 nsh 命令;wasm 目标用 Homebrew 的 llvm)
NSH=<nsh 路径> scripts/build-mobile-web.sh [输出目录]

# iOS 模拟器版 → mobile/prototype/dist-ios(stable 工具链,要装 aarch64-apple-ios-sim)
NSH=<nsh 路径> scripts/build-mobile-ios.sh [输出目录]
xcrun simctl install <设备> <输出目录>/gtree.app && xcrun simctl launch <设备> com.dobbylab.gtree
```

- `build-mobile-ios.sh` 把 `application-identifier` / `keychain-access-groups` 链进二进制的 `__TEXT,__entitlements` 段,钥匙串在模拟器里才能用
  (没有它 App 会按设计退回 Storage)。
- `xcrun simctl launch --stdout=<文件>` 能看到 `console.log`。别把文件放在 `/tmp` 下:模拟器会把 `/tmp` 映射到设备自己的 `data/tmp`。
- 网页版的 CSP 需要 `'unsafe-inline'`、`blob:` 和 `'wasm-unsafe-eval'`(nsh 运行时在同源 iframe 里动态建 import map);改 CSP 要在真浏览器的控制台里验,
  不能只看 `curl`。
- `scripts/bundle-macos.sh` 把网页版打进 `Contents/Resources/mobile-web`(带预压缩的 `.br` / `.gz`);网页和电脑端二进制必须来自同一个提交。

## 体验准则

1. **打开就是要你处理的事**:首页是**等你**,处理完有明确的「都处理完了」。
2. **一次一件,一下点完**:主要操作在拇指区;按钮文字写结果(「允许」,不是「确定」)。
3. **危险操作必须明确点按**;滑动只用于「稍后 / 跳过」。
4. **不出现实现词**(hook、PTY、jsonl…)。
5. **颜色只有四种意思**(同电脑端):红 = 需要你,琥珀 = 有风险,深青 = AI 在干活,绿 = 只给 git 新增;其余用灰;不用紫 / 靛蓝;一行最多一个带底色的元素。
6. 每次点按都有即时反馈;每次等待都有进度。
7. 动画跟手、可打断;系统「减少动态效果」时改成淡入淡出。
8. 长度不定的块有上限,超出就滚动或折叠。
9. 断线不吓人:回来自动重连,顶部一条细提示,不弹框。
10. 深浅色、横竖屏、大字号都要看过。横屏(高 < 520)时「等你」卡片左右排,命令不会被回答按钮挤没。

**防误操作**:

- 按风险分级:删除、push、装依赖、改 CI → 琥珀卡片,写一句人话,不给「以后这类都允许」,长按才允许。「以后这类都允许」写清确切范围,
  从不按命令前缀放行。
- 新卡片出现后 0.5 秒内不响应点按;点「允许」后先显示约 2 秒「已允许 · 撤回」再真正发出。
- 各处按钮排法一致:整宽「允许」在最下,「拒绝 / 以后这类都允许」在它上面一行,范围用小字写在下方。
- 回不去的操作(断开、忘掉)在原处展开一段确认,写清后果;不弹框。
- 点通知打开的是那一张卡,不是卡片堆最上面那张。

**终端**:长按选中复制(兜底是「选择文本」面板);输入法组字完成前不发送;图片路径点开进看图器。

**看图器**:从点击处放大展开,下拉关闭,捏合和双击缩放,左右滑切换图片,透明图显示棋盘格;改动页的图片有改前改后对比(滑杆 / 叠加 / 并排)。

## 测试

每个功能都要过:产品视角审一遍设计、对照上面的架构决定检查、真实跑一遍、按体验准则逐条过。

- 单元测试(手机):`node mobile/prototype/remote/<名字>.test.mjs`(route、route-race、link、diagnose、map、ident、mdns、secure、snapshot、
  term-size、e2e)和 `node mobile/prototype/newtask.test.mjs`。引了 i18n 的模块会带进 nsh,测试里给它打桩。
- 不连电脑的演示屏:`?demo=1&screen=<名字>`(引导、配对、换电脑、`remote:<路线>`、`reconnect:<原因>`、`long`、`empty`、`stale`、`chat` …;
  见 `remote/boot.ts` 的 `previewScreen`)。
- **端到端,不碰真 HOME、不用真 Claude**:
  `scripts/build-mobile-web.sh <目录>` → `scripts/e2e/convo.sh <目录>/gtree`(临时 HOME 和仓库,起开着远程访问的调试版,自动允许手机,
  标签里跑 `scripts/e2e/fakebin/claude`:它写会话记录、调 hook、画输入框和状态栏,把收到的按键 / 粘贴 / 图片记进 `fake.log`)→
  `node scripts/e2e/phone.mjs <地址> <截图> <等待> '<步骤>'`(无头 Chrome 经 CDP 模拟 390×844;步骤有 `tap` / `long` / `type` / `file` / `shot` / `eval`)。
  设 `PHONE_LANG=ja-JP` 改手机系统语言。
- 浏览器测试:用 CDP 的 `Emulation.setDeviceMetricsOverride` 模拟视口(别用 `--window-size`);重新构建后用新的浏览器 profile(service worker 缓存),
  但每个新 profile 都算一台新手机,开太多会撞上 `device_limited`。
- 调试环境变量:`GTREE_REMOTE=1`(调试版开远程访问,配临时 HOME 用)、`GTREE_REMOTE_ROUTES=lan,relay`(覆盖路线)、`GTREE_DEBUG_ALLOW_DEVICES=1`
  (自动允许手机,并把网页链接和 App 链接写进日志)、`GTREE_DEBUG_PANES` 的命令 `remote:<lan,relay>`(运行中改路线)、`termsize`、`claim:<n>`;
  `GTREE_DEBUG_OLD_POLL=1`(旧的轮询间隔,对比延迟用)。
- iOS:至少在模拟器里跑一次;手势、键盘和性能要在真机上确认后才算完成。

## 已知限制

- 时间线:还没有按提问跳转的界面,历史里的路径不能点,重连后滚动位置会重置。
- 改动 / diff 页只有演示数据(`?demo=1`);电脑还没实现 `/api/changes` / `/api/diff`。
- 对话视图:「电脑输入框有草稿时拒绝」和「断线后续传」只有单元测试覆盖。
- 还没在真机上验证:本地网络权限弹窗、设备签名下的钥匙串、Universal Link、App 推送。
- 要宿主原生代码补的 nsh 缺口:远程推送、实时活动、Face ID、Universal Link 转发;iOS 上 WKWebView 的输入辅助条暂时隐藏不了。
