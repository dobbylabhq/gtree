# 开发与运行

## 环境依赖

```bash
# 1. Rust toolchain(需要 nightly,GPUI 依赖)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup default nightly

# 2. macOS:Xcode Command Line Tools
xcode-select --install

# 3. Linux
sudo apt install libvulkan-dev libxcb-xfixes0-dev pkg-config

# Windows:安装 Visual Studio Build Tools 2022

# 4. AI tab:要装 Claude Code CLI(`claude`)。gtree 用你的 shell 以 `-lic`(登录 + 交互)
#    起它,所以只要你平时在终端里能直接敲 `claude`,gtree 里就找得到 —— PATH 来自
#    .zprofile / .zshrc,从 Finder / Dock 启动也一样
```

## 构建与运行

```bash
# 运行(指定仓库,推荐)
cargo run -p gtree-ui -- --repo /path/to/your/git/repo
# 运行(自动检测当前目录)
cargo run -p gtree-ui
cargo run -p gtree-ui -- --repo . --tab ai   # 直接进某个视图:overview graph diff snapshot file ai network(不给就回到上次停的那页)

# 测试
cargo test -p gtree-core    # 核心逻辑,无 UI 依赖,最快
cargo test                  # 全部

# release
cargo build --release -p gtree-ui

# macOS 预发布版:打成 target/gtree.app(「gtree Dev」;改完功能验收用这个)
# 打包会先跑 scripts/build-mobile-web.sh,把手机网页放进 Contents/Resources/mobile-web(要 nsh + Homebrew 的 llvm,缺了直接失败)
scripts/bundle-macos.sh && open target/gtree.app

# macOS 正式版:打包当前提交,装到 ~/Applications/gtree.app(「gtree」)
scripts/release-macos.sh            # 工作区不干净会拒绝;确实要带上改动加 --allow-dirty

# 发布给别人用:升版本号 → 提交 + tag → 打包 → 传到公开仓库 dobbylabhq/gtree-releases
scripts/publish-macos.sh [patch|minor|major|x.y.z] --notes "这版改了什么"   # 需要 gh auth login
```

**给别人装(只需一次)**,之后 gtree 自己提示「更新并重启」:

```bash
curl -fsSL https://gtree.dobbylab.com/install.sh | bash
```

安装和更新都经下载中转 `gtree-dl.dobbylab.com`(Cloudflare Worker,代码与部署见
[infra/dl-worker/README.md](../infra/dl-worker/README.md)),它顺路记下载数和日活;看统计打开 https://gtree-dl.dobbylab.com/dashboard,输入 `STATS_TOKEN`。

装到 `~/Applications/gtree.app`。别让人从浏览器下 zip —— 浏览器给文件打隔离标记,
未签名的 app 会被 Gatekeeper 拦下。目前只打 Apple Silicon(arm64)包。
自动更新的原理见 [architecture.md](architecture.md#自动更新updaterrs--apprs)。

两个渠道互不影响:预发布版每做完一个功能就重新打包、重启;正式版**只有跑
`release-macos.sh` 才更新**,适合当日常主力。两者 bundle id 不同
(`com.dobbylab.gtree.dev` / `com.dobbylab.gtree`),可以同时开着。
装的是哪个提交,看 `Info.plist` 的 `CFBundleVersion`(Finder「显示简介」里的版本号后半段):

```bash
defaults read ~/Applications/gtree.app/Contents/Info.plist CFBundleVersion
```

两者共用 `~/.gtree/`(最近打开的仓库等)。Claude Code 集成(设置面板里装,或 `gtree install-claude`)
的 hook 和 MCP 调的是固定入口 `~/.gtree/bin/gtree`,入口再转到真正的程序。**正式版每次启动把入口改指向
自己**,dev 版不碰 —— 所以 hook 平时跟着正式版走。想让 hook 临时走 dev 版:在 dev 版设置里点「重新安装」
(或 `target/release/gtree install-claude`),入口就指向它,直到下次启动正式版。

## 导出源码公开版

公开仓库 `dobbylabhq/gtree`(AGPL-3.0)是私有仓库的过滤版,**一个私有提交对应一个公开提交**,作者和时间照原样、提交说明用英文。
用 `scripts/export-oss.sh`(本地目录 `../gtree-oss`):

1. `scripts/export-oss.sh pending`:列出还没导出、且动到公开文件的提交(带中文原说明);
2. 照着写一份英文译文文件(每段 `=== <7 位提交号>` 开头,Conventional Commits;去掉待办编号、不公开的文件名);
3. `scripts/export-oss.sh sync <译文文件>`:逐个重放,每个提交都过敏感词 + gitleaks,过不了就停;
4. `git -C ../gtree-oss push`(推送前先问作者)。

不公开的目录名单在脚本开头的 `EXCLUDE`,敏感词在 `BAD`。`oss/` 按仓库根的结构叠上去:README / LICENSE / 社区文件 / `.github`,
以及英文文档 —— 英文版盖住同名中文原文,中文原文改名成 `*.zh-CN.md` 留着。**改了中文文档的要点,同步改 `oss/` 里的英文版。**

## 在终端里打开(像 `code`)

```bash
gtree .                         # 打开当前文件夹所在的项目,并切到它所在的那条 worktree
gtree src/main.rs:20:5          # 打开文件并把光标放到第 20 行第 5 列(`:列` 可省)
gtree -g src/main.rs:20         # `code -g` 的兼容写法(行列本来就认,写不写都行)
gtree a.rs b.rs ../other-repo   # 一次多个
```

- 已经开着 gtree:请求经单实例通道交给它(`~/.gtree/gui.sock`,Dev 版 / `cargo run` 用 `gui-dev.sock`),命令立刻返回 0,
  不会出第二个窗口;界面切到那个项目 / 那条线、在主区域打开文件并提到前台。
- 没开:`.app` 里的用 `open -a` 拉起来(不挂在终端上),裸二进制另起一个脱离终端的进程,等它的通道就绪再交过去(最多 30 秒)。
- 相对路径按敲命令时的目录解析;路径不存在时报错、返回 1。文件名本身带 `:数字` 且真有这个文件时当文件名。
- 不在任何 git 仓库里的文件夹照样打开成项目;不在 git 仓库里的**文件**在单独的文件窗口里打开(不把所在目录加成项目,也不定位行号)。
- PATH:gtree 里的内嵌终端自带(`~/.gtree/bin` 前置进 PATH,并设 `GTREE_SOCK` = 本实例的通道,在哪个窗口里敲就开在哪个实例);
  系统终端里**默认就装好**(`cli_install.rs`):
  - **何时装**:curl 安装脚本装完 .app 跑一次 `gtree install-cli --auto`;从浏览器下载拖进应用程序的,正式版(`com.dobbylab.gtree`)
    **第一次启动**时自动装一次,装好后右上角一次性通知「已安装 gtree 命令:在终端里输入 gtree . 打开当前项目」(写的是 shell 配置时说
    「新开的终端窗口里…」),引导开着就等它关掉再提示。Dev 版 / `cargo run` / `--snapshot` / `GTREE_DEBUG_*` / dev.sh / 被 macOS
    转移运行的(从下载处直接打开)都不自动装。只装一次:`~/.gtree/settings.json` 记 `cli_auto_installed`,用户在设置里手动装 / 卸过也记上 ——
    **手动卸了就不再装回去**(重跑安装脚本也不装)。失败只写日志,下次启动再试;设置里照样能手动装。
  - **装在哪**(不 sudo、不覆盖别人的同名文件):按 `/opt/homebrew/bin` → `/usr/local/bin` → `~/.local/bin` → `~/bin` 的顺序,
    找第一个**在用户终端 PATH 里**、`gtree` 这个名字空着、建得了软链的目录,建 `gtree → ~/.gtree/bin/gtree`。PATH 用登录 shell
    取(`$SHELL -l -c /usr/bin/env`,3 秒超时;从 Finder 起的 App 自己的 PATH 不算数),取不到用本进程 PATH + `/etc/paths`。
    都不行才往登录 shell 配置末尾加一行带 `# added by gtree: gtree command` 标记的 PATH:zsh `~/.zprofile`;bash 写已有的
    `~/.bash_profile` / `~/.bash_login` / `~/.profile` 里第一个(都没有才建 `~/.bash_profile`);fish 写 `~/.config/fish/conf.d/gtree.fish`。
  - **卸载**(设置里的「卸载」、⌘⇧P、`gtree uninstall-cli`、设置 → 卸载 gtree):四个候选目录里**指向 `~/.gtree/bin/gtree` 的**软链都删
    (别人的同名文件、坏链接不碰),各配置文件里带标记的那行都删、其余一字不动,fish 那个文件删空了整个删。卸载 gtree 时这一步在进程里做
    (不依赖 `~/.gtree` 之外的东西,也没人会写回来),`~/.gtree` 照旧交给退出后的脚本删。
  - 手动:设置 → 通用 → gtree 命令(或 ⌘⇧P「安装 gtree 命令到 PATH」),或 `gtree install-cli` / `gtree uninstall-cli`。
  - 测试开关:`GTREE_CLI_BIN_DIR=<临时目录>` 把候选目录换成这一个(并当它在 PATH 里)—— **别在真机器上往系统目录里写**;
    `GTREE_CLI_AUTO_TEST=1` 让调试版也走首次启动的自动安装。实测:
    `env -i HOME=<临时> PATH=/usr/bin:/bin SHELL=/bin/zsh GTREE_CLI_AUTO_TEST=1 GTREE_CLI_BIN_DIR=<临时>/bin target/debug/gtree --snapshot x.png --snapshot-delay 3`。
    安装脚本整套可以离线跑:`GTREE_DL=file://<目录>`(里面放自制的 `latest.json` + zip),`open` 用 PATH 里的桩替掉。
- Finder:对文件夹 / 文本文件右键「打开方式 → gtree」、拖到 Dock 图标、`open -a gtree <路径>` 走同一个入口(只有打包成 .app 后才有,
  `LSHandlerRank = Alternate`,不抢默认程序)。冷启动时也能打开。
- 调试 / 截图实例(dev.sh、`--snapshot`、`GTREE_DEBUG_*`)**不听**通道,也不因为收到请求抢前台;验收时设 `GTREE_LISTEN=1` 强制听
  (临时 HOME 的路径别太长:Unix socket 路径上限 104 字节,scratchpad 下的 HOME 放不下,用 `mktemp -d "$TMPDIR/gth.XXXX"`)。

## 子命令

```bash
gtree --help                                          # 子命令一览
gtree <路径>[:行[:列]] …                              # 在 gtree 里打开(见上一节)
gtree worktrees [--repo <path>]                       # worktree + 分支状态,JSON 到 stdout
gtree claude-sessions [--repo <path>] [--search <q>]  # 本仓库的 Claude Code 历史会话 / 搜索对话内容,JSON 到 stdout
gtree snapshot --repo <path> --label "<一句话改动>"   # (旧版)记录一轮快照;已由时间线的检查点取代
gtree agent-event                                     # 从 stdin 读 agent hook 事件(供 hook 调用)
gtree install-claude [--dir <path>] [--no-mcp]        # 装 Claude Code 集成(hook + MCP + 会话开始的上下文注入);
                                                      # 推荐在 设置 → Claude Code 集成 里装。不给 --dir 用记录里的位置
gtree uninstall-claude [--no-mcp]                     # 卸载:删 gtree 的 hook 条目(含旧位置的)、脚本、MCP
gtree install-cli [--auto]                            # 系统终端里的 gtree 命令(--auto:只装一次,卸过就不装,安装脚本用)
gtree uninstall-cli                                   # 拿掉:所有候选目录里指向自己的软链 + shell 配置里带标记的行
gtree deps [--json]                                   # 已登记项目之间的依赖(先重新识别一遍)
gtree deps add <项目> <被依赖项目> [说明]             # 手动声明依赖(清单里看不出来的,比如网站调后端接口)
gtree deps rm <项目> <被依赖项目>                     # 删掉手动声明的依赖
gtree mcp                                             # 给 agent 的 MCP 服务(stdio);install-claude 会注册
gtree session-context                                 # SessionStart hook 用:stdin 收 payload,输出 additionalContext
```

### Agent 协作网络(`gtree mcp` / `gtree deps`)

设计见 [agent-network.md](agent-network.md)。数据在本地账本 `~/.gtree/gtree.db`(SQLite)。

```bash
# 手动试 MCP 服务(一行一条 JSON-RPC):
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"who_is_working","arguments":{}}}' | gtree mcp
```

**模拟器工具(`sim_*`)**要本机装 Xcode 和至少一个 iOS 运行时(没有时 `xcodebuild -downloadPlatform iOS`)。没装时这些工具不出现。
用临时仓库试,别拿自己的项目:设备按 worktree 建,名字以 `gtree · ` 开头,建在 gtree 自己的设备组 `<GTREE_SIM_DIR>/devices`
(默认 `~/.gtree/sim/devices`)里 —— `xcrun simctl list` 看不到,要 `xcrun simctl --set ~/.gtree/sim/devices list devices`。
清理:`xcrun simctl --set <目录> delete all`(只对自己的目录用)并删掉 `<GTREE_SIM_DIR>/*.json` 登记;`sim_build` 的编译缓存在
`~/Library/Caches/gtree/build/`,直接删。早期版本建在 Xcode 默认组里的旧设备迁移后不再归 gtree 管,在 Xcode 的设备列表里删。
调试版模拟拖放安装:`GTREE_DEBUG_DROP="<秒>,<x>,<y>,<松手前停的毫秒>;<文件路径>"`(逻辑坐标,窗口 1280×800,右面板的手机画面大约在 1130,460)。
App 的 stdout / stderr(`sim_logs` 读的那份)在 `<GTREE_SIM_DIR>/logs/<udid>/<bundle id>.log`(默认 `~/.gtree/sim/logs/…`,上一次启动的是 `.prev.log`),
只有经 gtree 启动的(`sim_launch` / `sim_build` / 拖放安装)才有;`GTREE_SIM_DIR` 设在 /tmp 下时,模拟器把它写进了 `<设备组>/<udid>/data/tmp/…`。
`sim_crashes` 读 `~/Library/Logs/DiagnosticReports/*.ips`(`GTREE_CRASH_DIR` 可改),只读,自己造的崩溃报告留着无害。
量画面帧率:`cargo run --release -p gtree-sim --example seed_rate <udid>`。
**别真的跑 `xcodebuild -downloadPlatform iOS`**(运行时好几 GB):测「下载 iOS 运行时」时用 `GTREE_SIM_DOWNLOAD_CMD="<脚本>"` 把命令换成
打印假进度的脚本(交给 `/bin/sh -c`,输出 `…: 45.2% …` 这种百分比、用 `\r` 刷新);调试版的 `GTREE_DEBUG_SIM_RUNTIMES=<json>` 用一份构造的
`simctl list runtimes -j` 代替本机的(删掉某些机型的 supportedDeviceTypes、加一个 `isAvailable:false` 的运行时),界面和 MCP 里就出现
「需要下载运行时」「运行时不可用」的机型,不用真去删运行时。

| 环境变量 | 作用 |
|---|---|
| `GTREE_DB` | 账本位置(默认 `~/.gtree/gtree.db`);测试 / 截图时指向一份拷贝,别写真实账本 |
| `GTREE_ASK_MODEL` | 「问」时分身用的模型(默认跟对方会话一样;省钱可设 `haiku`) |
| `GTREE_CLAUDE_BIN` | claude 可执行文件位置(从 Finder 启动没有用户 PATH 时用) |
| `GTREE_SIM_DIR` | 模拟器登记表位置(默认 `~/.gtree/sim`),设备组在它下面的 `devices/`;测试时指向临时目录。MCP 进程和界面要设成同一个 |
| `GTREE_SIM_BUILD_DIR` | `sim_build` 的编译缓存根目录(默认 `~/Library/Caches/gtree/build`,每个 worktree 一个子目录) |
| `GTREE_CRASH_DIR` | `sim_crashes` 读崩溃报告的目录(默认 `~/Library/Logs/DiagnosticReports`) |
| `GTREE_FORK` | 由 gtree 自己给分身设置:分身不能再问别人、它触发的 hook 被忽略。别手动设 |
| `GTREE_OPEN_SETTINGS` | 启动就打开设置面板(截图验收用):分类名 `general` / `agent`(旧名 `claude`)/ `remote` / `plugins` / `team` / `privacy` / `about` 打开到那一类;`uninstall` 到「隐私与数据」并展开删除确认;`search:<词>` 搜索框里填好这个词;其他值打开到上次看的分类 |
| `GTREE_WINDOW_SIZE` | `<宽>x<高>`(如 `640x720`):主窗口初始大小,截窄窗口用(默认 1280×800)。注意小窗口在后台时容易被前面的窗口整个挡住、只画第一帧,截不到就看日志 |

截 Claude Code 集成相关的界面**一律用临时 HOME**,绝不对真实的 `~/.claude` 装 / 卸:

```bash
H=$(mktemp -d); mkdir -p $H/.claude
HOME=$H GTREE_LANG=en GTREE_OPEN_SETTINGS=claude gtree --repo . --snapshot /tmp/claude-settings.png
HOME=$H gtree install-claude --no-mcp     # 想截「已安装」的样子:装进临时 HOME(--no-mcp 不动 claude 的配置)
```

### 开发:常驻窗口 + 自动重启(`scripts/dev.sh`)

```bash
scripts/dev.sh --repo . --tab network   # 起一个常驻的调试窗口;改了 .rs / .svg / Cargo.toml 就自动编译、原地重启
scripts/dev.sh snap out.png             # 让正在跑的那个窗口截下自己(不另开实例,不需要屏幕录制权限)
```

GPUI 是原生程序,不能在运行中替换代码,所以「热更新」= 自动编译 + 重启,一般几秒。编译失败时保留旧窗口,
错误在 `target/dev/build.log`。改界面时开着它,人一直看着同一个窗口就能看到变化 —— 别反复起实例截图再关
(窗口一闪一闪的,看的人很难受)。

**调试实例后台启动、不抢焦点**(`crates/gtree-ui/src/background.rs`):`scripts/dev.sh` 的常驻窗口、`--snapshot`
截图实例、带任何 `GTREE_DEBUG_*` 开关启动的实例,都不激活应用、窗口不成为 key 窗口,并塞到用户当前最前面那个窗口的
**正下方**(不盖住用户正在用的窗口)。`GTREE_BACKGROUND=1` 强制后台(dev.sh 默认设上),`GTREE_BACKGROUND=0`
强制前台(比如 `GTREE_BACKGROUND=0 scripts/dev.sh` 想让窗口直接跳出来)。正式版 / gtree Dev 双击、`open`、
自更新重启都不带这些,照旧到前台;后台实例之后从 Dock 点开的窗口也照常到前台。
后台窗口里 `dev.sh snap` / `--snapshot` 截图、`GTREE_DEBUG_CLICK` / `GTREE_DEBUG_KEYS` 实测照常;
红绿灯是灰的、代码编辑器不画选区(窗口不在前台时的正常样子)。

### 启动参数(开发 / 截图用)

```bash
gtree --repo . --tab network                         # 直接进某个视图(graph / diff / snapshot = 改动的三段);不给就回到上次停的那页
gtree --tab network --select /path/to/worktree       # 协作视图里预先选中一个 worktree(弹出输入框)
gtree --tab file --find workspace                     # 打开跨文件搜索并搜这个词(截图看搜索界面)
gtree --tab network --snapshot out.png [--snapshot-delay 8]   # 等几秒后截下自己的窗口存 PNG,然后退出
```

首次启动引导的开关(截图验收 / 开发用):

| 环境变量 | 作用 |
|---|---|
| `GTREE_NO_ONBOARDING=1` | 不弹首次启动引导(开发 / CI) |
| `GTREE_FORCE_ONBOARDING=1` | 不管有没有看过都弹(`--snapshot` 模式下也弹);这样弹出来的不写「看过了」标记 |
| `GTREE_ONBOARDING_PAGE=n` | 配合上一条,从第 n 页(1…6)开始 |
| `GTREE_THEME=light\|dark` | 强制深浅色(默认跟系统),截深浅两套图不用去改系统外观 |
| `GTREE_REDUCE_MOTION=1` | 按系统「减少动态效果」处理:引导只淡入淡出、动图换海报静帧 |

```bash
GTREE_FORCE_ONBOARDING=1 GTREE_ONBOARDING_PAGE=3 GTREE_LANG=ja GTREE_THEME=dark \
  gtree --snapshot onboarding-ja-dark-3.png --snapshot-delay 5
```

**锁屏时截图是一张白图**(不报错),引导的毛玻璃背板这时也会退回纯色遮罩 —— 视觉验收要在解锁时做。
想看「新用户第一次启动」的完整流程又不动自己的 `~/.gtree`,用临时 HOME:`HOME=$(mktemp -d) gtree`。

`--snapshot` 截的是 gtree **自己的窗口**,不需要「屏幕录制」权限(系统 `screencapture` 没有这个
权限时只拍得到壁纸和菜单栏)。做界面验收、给文档配图都用它。

### `gtree worktrees` —— 供外部程序调用

给脚本 / 其他工具 / agent 读的结构化出口。输出 JSON 到 stdout,出错时 stderr + 非零退出。

```bash
gtree worktrees | jq '.worktrees[] | select(.merged) | .branch'   # 已合并、可以清理的分支
gtree worktrees | jq '.worktrees[] | select(.dirty).name'         # 还有未提交改动的 worktree
```

```jsonc
{
  "repo": "/path/to/main-worktree",
  "default_branch": "main",
  "generated_at": 1788763620,          // unix 秒
  "worktrees": [
    {
      "name": "wt-feature",
      "path": "/path/to/wt-feature",
      "branch": "feat/x",              // detached 时是 "(短oid)",不是分支名
      "head": "1dedf68",
      "detached": false,               // 判 detached 读这个,别去解析 branch 的括号
      "is_main_worktree": false,
      "is_default_branch": false,
      "is_locked": false,
      "dirty": true,
      "change_count": 3,
      "ahead": 1,                      // 相对上游;无上游时为 0
      "behind": 0,
      "pushed": true,
      "merged": false,
      "merge_request": null
    }
  ]
}
```

几个字段的边界值得说清楚:

- **`merged`** —— 已合并进主分支,**覆盖 squash 与 rebase 合并**(试合并比对树 oid,
  不只是查祖先,见 `git_ops::is_merged`)。主分支自身与 detached 恒为 `false`:
  「合并进主分支」对它们没有意义,用 `is_default_branch` / `detached` 区分,
  **不要读成「还没合」**。
- **`pushed`** —— `origin/<branch>` 存在。看的是本地远程跟踪引用,**取决于最后一次
  fetch**。在意时效就先 `git fetch`。
  (为什么不看 `ahead`/`behind`:无上游时它们是 `0/0`,和「已推送且同步」长得一样。)
- **`merge_request`** —— **恒为 `null`**。git 里没有 MR 这个概念,要拿真实状态得问
  GitLab / GitHub API。字段先占位,以后补上时调用方不必改 schema。

### `gtree claude-sessions` —— 本仓库的 Claude Code 历史会话

列出在本仓库**任一 worktree** 里发生过的 Claude Code session,最近的在前。
扫描耗时与读取量打到 stderr,stdout 只有 JSON。

```bash
gtree claude-sessions | jq -r '.sessions[] | "\(.ended[:10])  \(.title)"'
gtree claude-sessions | jq '.sessions[] | select(.prompts < .total_prompts)'   # 只有一部分在本仓库的
```

```jsonc
{
  "repo": "/path/to/repo",
  "worktrees": ["/path/to/repo", "/path/to/wt-feature"],
  "projects_dir": "~/.claude/projects",
  "sessions": [
    {
      "session_id": "5f9d03b8-…",
      "file": "~/.claude/projects/-path-to-repo/5f9d03b8-….jsonl",  // 全文
      "title": "Code diff 上下文显示",       // Claude Code 生成的标题,可能为 null
      "first_prompt": "这个代码 diff 应该…",  // 本仓库内第一条真人提问,截断 200 字
      "started": "2026-10-06T02:07:29.990Z",
      "ended": "2026-10-06T02:49:12.000Z",
      "branches": ["main"],                  // detached 时 Claude Code 记成 "HEAD"
      "cwds": ["/path/to/repo"],
      "prompts": 10,                         // 本仓库内的真人提问数
      "total_prompts": 10                    // 整个 session 的真人提问数
    }
  ]
}
```

- **归属按每条记录的 `cwd`**,不按 `~/.claude/projects/` 的文件夹名:从上级目录启动、
  中途进入本仓库的 session 也算,但只统计在本仓库内的部分 —— `prompts < total_prompts`
  就是这种情况(`prompts` 可以是 0:只有 agent 进来干活,人没在这儿提问)。
- **「真人提问」**只算人打的字:排除工具结果、`<task-notification>` 之类的系统包装、
  中断提示;助手干活时插进来的消息(`queued_command` 附件)计入。
- **已删除的 worktree 查不到**:它们不在 `git worktree list` 里了,而 jsonl 只记路径。
- 只读,不改 `~/.claude/` 下任何文件。release 构建全量扫 600MB 约 0.5 秒。
- `--search "<词> <词>"`:改为输出命中(`session_id` / `title` / `role` / `ts` / `line` /
  `snippet`),最近的在前,最多 200 条。规则同 AI tab 的搜索:多词 AND、英文不分大小写、
  只搜提问与回复。`line` 是该 jsonl 文件里的行号(0 起)。

## AI 功能配置(规划中,gtree-ai 尚未接入)

项目根目录创建 `.env`(不提交 git):

```env
GTREE_AI_PROVIDER=anthropic
GTREE_AI_API_KEY=sk-ant-...
GTREE_AI_MODEL=claude-haiku-4-5-20251001    # 标注用 haiku,快且便宜
# 或本地 LLM(ollama)
GTREE_AI_PROVIDER=openai_compatible
GTREE_AI_BASE_URL=http://localhost:11434/v1
GTREE_AI_MODEL=llama3
```

## FAQ

**为什么不用 Tauri?** Tauri 抽象了窗口材质 API(NSVisualEffectView/Mica),无法做原生毛玻璃;
GPUI 直接调平台图形 API。

**为什么不用 gitoxide 异步 API?** GPUI 异步基于 async-std,gitoxide 同步 API 经
`cx.background_executor()` 在后台线程调用更简单可控;待 gix-async 成熟可迁移。

**diff 对大仓库性能?** `gtree-core::diff` 全程 Rust 无 FFI;大 diff 走后台线程,UI 显示 loading。

**从 Claude Code 里 `cargo run` 起 gtree,AI tab 的 claude 会不会以为自己是子会话?** 不会。
Claude Code 会往子进程注入 `CLAUDECODE`、`CLAUDE_CODE_*` 等标记(继承下去,子 claude 会关掉
记录保存);gtree 启动时先把它们清掉(`main.rs` 的 `forget_parent_claude_session`)。

**命令行起的调试窗口截图是空的 / 停在启动那一帧?** 窗口落在看不见的地方(被挡住、在别的
桌面空间、你正在用别的全屏 app)时,macOS 会暂停它的绘制,数据加载完了画面也不更新。
不是代码问题:把窗口切到前台就会刷新。自动化验证别依赖截图,改用日志或终端包的
`GPUI_TERM_DUMP` 这类文本导出。

**gpui / gpui-component 怎么升级?** 都走 crates.io,`Cargo.toml` 里用 `=` 精确锁版本。
gpui-component 每个版本只保证和一个 `gpui-pre` 快照能编译(配对写在它仓库根 `Cargo.toml` 的
`gpui = { package = "gpui-pre", version = "=x.y.z" }`),所以 `gpui` / `gpui_platform` /
`gpui_component` / `gpui_kit_assets` 四个要一起改。改完逐个 tab 截图看一遍(浮层、编辑器、
终端、Graph 画布最容易被 API 变化悄悄影响)。2026-10-08 从 git 版(2026-06 初)升到
gpui-pre 0.3.8 + gpui-component 0.7.1。
