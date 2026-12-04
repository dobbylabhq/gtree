# 开发

> English: [development.md](development.md)

## 环境依赖

```bash
# 1. Rust(我们在 nightly 上开发,stable 未验证)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup default nightly

# 2. macOS:Xcode Command Line Tools
xcode-select --install

# 3. Linux
sudo apt install libvulkan-dev libxcb-xfixes0-dev pkg-config

# Windows:Visual Studio Build Tools 2022

# 4. AI 视图:你要用的 agent 的命令行 —— Claude Code(`claude`)、Codex(`codex`)、Antigravity(`agy`)。
#    gtree 用你的 shell 以 `-lic`(登录 + 交互)启动它们,所以终端里能直接敲的命令,gtree 里就找得到 ——
#    PATH 来自 .zprofile / .zshrc,从 Finder / Dock 启动也一样。
```

如果你的 `cargo` 对本地 crate 默认用 Cranelift 后端,构建时加 `CARGO_DEV_CRANELIFT=0`
(`vendor/gpui-base` 用到的 `__mod_init_func` 链接段 Cranelift 不支持)。

## 构建与运行

```bash
# 指定仓库运行(推荐)
cargo run -p gtree-ui -- --repo /path/to/your/git/repo
# 从当前目录识别仓库
cargo run -p gtree-ui
cargo run -p gtree-ui -- --repo . --tab ai   # 直接打开某个视图:ai / graph / diff / network
                                             # (不给就回到上次停的那页)

# 测试
cargo test -p gtree-core    # 核心逻辑,不依赖 UI,最快
cargo test                  # 全部

# Release 构建
cargo build --release -p gtree-ui

# macOS 应用包:target/gtree.app(「gtree Dev」,bundle id com.dobbylab.gtree.dev)
# 会先跑 scripts/build-mobile-web.sh,把手机网页拷进 Contents/Resources/mobile-web
# (需要 nsh 和 Homebrew 的 llvm,缺了直接失败)
scripts/bundle-macos.sh [release|debug] && open target/gtree.app
```

- `bundle-macos.sh` 对整个包做临时签名(ad hoc),再用 `codesign --verify --strict` 校验。变量 `GTREE_APP`、`GTREE_APP_NAME`、
  `GTREE_BUNDLE_ID` 分别覆盖输出路径、显示名和 bundle id。
- 正式版的 bundle id 是 `com.dobbylab.gtree`,开发包是 `com.dobbylab.gtree.dev`,两者可以同时开着,共用 `~/.gtree/`(最近打开的仓库、设置、账本)。
- **从源码构建的版本不会自动更新。** 只有正式版的包会检查更新。
- 构建对应的提交记在 `CFBundleVersion` 里(工作区有改动时带 `-dirty`):
  `defaults read target/gtree.app/Contents/Info.plist CFBundleVersion`。
- agent 集成(Claude Code、Codex、Antigravity;在设置里装,或用 `gtree install-claude` / `install-codex` / `install-antigravity`)调用的是固定入口
  `~/.gtree/bin/gtree`,由它转到真正的程序。正式版每次启动都把入口改指向自己,开发版不碰。想让 hook 临时走你自己的构建:在它的设置里点
  「重新安装」(或运行 `target/release/gtree install-claude`),入口就指向它,直到下次启动正式版。

## 在终端里打开(像 `code`)

```bash
gtree .                         # 打开当前文件夹所在的项目,并切到它所在的 worktree
gtree src/main.rs:20:5          # 打开文件,光标放在第 20 行第 5 列(`:列` 可省)
gtree -g src/main.rs:20         # 兼容 `code -g` 的写法
gtree a.rs b.rs ../other-repo   # 一次打开多个
```

- gtree 已经开着时,请求经单实例通道交给它(`~/.gtree/gui.sock`;开发包和 `cargo run` 用 `gui-dev.sock`)。命令立即返回 0,不会出现第二个窗口;
  gtree 切到那个项目 / worktree、打开文件并提到前台。
- 没开着时:`.app` 用 `open -a` 拉起;裸二进制另起一个脱离终端的进程,等它的通道就绪后再把请求交过去(最多 30 秒)。
- 相对路径按 shell 当前目录解析;路径不存在报错(退出码 1)。文件名本身真的以 `:<数字>` 结尾时按文件名处理。
- 不在任何 git 仓库里的文件夹照样作为项目打开;不在仓库里的**文件**在单独的文件窗口里打开。
- Unix socket 路径上限约 104 字节;路径太长时 gtree 退到 `/tmp/gtree-<uid>/<HOME 短哈希>-…sock`。

**PATH。** gtree 的内嵌终端把 `~/.gtree/bin` 放在 PATH 最前,并把 `GTREE_SOCK` 设为当前实例。系统终端里用 `gtree install-cli`
(或 设置 → 通用 → gtree 命令,或 ⌘⇧P「安装 gtree 命令到 PATH」):

- **装在哪**:按 `/opt/homebrew/bin` → `/usr/local/bin` → `~/.local/bin` → `~/bin` 的顺序,取第一个在登录 shell 的 PATH 里
  (经 `$SHELL -l -c /usr/bin/env` 读取,3 秒超时)、还没有 `gtree`、而且可写的目录,建软链 `gtree → ~/.gtree/bin/gtree`。不用 sudo,
  从不覆盖别人的文件。
- 都不行时,往登录 shell 的配置末尾加一行带 `# added by gtree: gtree command` 标记的 PATH:zsh 写 `~/.zprofile`;bash 写
  `~/.bash_profile` / `~/.bash_login` / `~/.profile` 里第一个已存在的(都没有才建 `~/.bash_profile`);fish 写 `~/.config/fish/conf.d/gtree.fish`。
- `gtree install-cli --auto` 只装一次(在 `~/.gtree/settings.json` 记 `cli_auto_installed`),手动卸载过就不再装回去。开发版、`cargo run`、
  `--snapshot`、`GTREE_DEBUG_*` 和 `dev.sh` 从不自动安装。
- `gtree uninstall-cli` 只删指向 `~/.gtree/bin/gtree` 的软链和带标记的那几行。
- 测试:`GTREE_CLI_BIN_DIR=<临时目录>` 把候选目录换成这一个(并视为在 PATH 里)—— **别在真机器上往系统目录里写**;`GTREE_CLI_AUTO_TEST=1`
  让调试版也走首次启动的自动安装:
  `env -i HOME=<临时> PATH=/usr/bin:/bin SHELL=/bin/zsh GTREE_CLI_AUTO_TEST=1 GTREE_CLI_BIN_DIR=<临时>/bin target/debug/gtree --snapshot x.png --snapshot-delay 3`。

**Finder。** 文件夹 / 文本文件的「打开方式 → gtree」、拖到 Dock 图标、`open -a gtree <路径>` 走同一个入口(只有 `.app` 才有;
`LSHandlerRank = Alternate`,不会抢成默认程序)。

调试 / 截图实例(`dev.sh`、`--snapshot`、`GTREE_DEBUG_*`)不监听通道,收到请求也不抢前台。测试时用 `GTREE_LISTEN=1` 强制监听;
临时 HOME 的路径要短(`mktemp -d "$TMPDIR/gth.XXXX"`)。

## 子命令

```bash
gtree --help                                          # 列出子命令
gtree <路径>[:行[:列]] …                              # 在 gtree 里打开(见上一节)
gtree worktrees [--repo <path>]                       # worktree + 分支状态,JSON
gtree claude-sessions [--repo <path>] [--search <q>]  # 本仓库的 Claude Code 会话 / 搜索对话内容,JSON
gtree snapshot --repo <path> --label "<一句话>"       # (旧版)记一轮快照;已由时间线的检查点取代
gtree agent-event                                     # 从 stdin 读 agent 的 hook 事件(由 hook 调用)
gtree install-claude [--dir <path>] [--no-mcp]        # 装 Claude Code 集成(hook + MCP + 会话开始时注入上下文);
                                                      # 在 设置 → Agent 里装更方便
gtree uninstall-claude [--no-mcp]                     # 删 gtree 的 hook 条目(含旧位置的)、脚本、MCP
gtree install-codex | uninstall-codex [--no-mcp]      # Codex 同上(写 ~/.codex/hooks.json 并标为受信任)
gtree install-antigravity | uninstall-antigravity [--no-mcp]   # Antigravity(agy)同上
gtree install-agent | uninstall-agent <claude|codex|antigravity> [--no-mcp]   # 上面几条的通用写法
gtree install-cli [--auto]                            # 把 `gtree` 放进系统终端的 PATH
gtree uninstall-cli                                   # 拿掉
gtree deps [--json]                                   # 已登记项目之间的依赖(先重新识别一遍)
gtree deps add <项目> <被依赖项目> [说明]             # 手动声明清单里看不出的依赖(比如网站 → 后端接口)
gtree deps rm <项目> <被依赖项目>                     # 删掉手动声明的依赖
gtree mcp                                             # 给 agent 的 MCP 服务(stdio);由各 install-* 命令注册
gtree call <工具> 键=值 …                             # 在命令行里调 gtree 给 agent 的工具
gtree handoff <agent> [--note "…"] [--task <id>] [--force]   # 换个 agent 接着做这条 worktree 上的任务(handoff.zh-CN.md)
gtree session-context                                 # SessionStart hook:stdin 收 payload,输出 additionalContext
gtree edit-guard                                      # PreToolUse / PostToolUse / Stop hook:同一文件被改的提醒
```

`handoff` 的 `<agent>` 取 `claude`、`codex` 或 `antigravity`。

hook 用的子命令(`agent-event`、`edit-guard`、`session-context`)不管输入是什么(坏 JSON、不是 git 目录、空 stdin),都返回 0,
并输出该 agent、该事件下合格的「放行」响应。

在 Claude Code 或 gtree 终端里测试 `gtree call`、`gtree handoff` 或 MCP 时,用 `env -i …` 起:继承来的 `GTREE_SOCK`、`CLAUDE_CODE_SESSION_ID`、
`GTREE_TAB` 会让测试连到你正开着的 gtree、认成你自己的会话。`gtree call` 的整数参数会变成浮点数(`id=3` → `3.0`)。

### Agent 协作网络(`gtree mcp` / `gtree deps`)

设计见 [agent-network.zh-CN.md](agent-network.zh-CN.md)。数据在本地账本 `~/.gtree/gtree.db`(SQLite)。

```bash
# 手动试 MCP 服务(一行一条 JSON-RPC):
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"who_is_working","arguments":{}}}' | gtree mcp
```

**模拟器工具(`sim_*`)**需要 Xcode 和至少一个 iOS 运行时(`xcodebuild -downloadPlatform iOS`);没有时这些工具不出现。用临时仓库试。
设备按 worktree 建,名字以 `gtree · ` 开头,建在 gtree 自己的设备组 `<GTREE_SIM_DIR>/devices`(默认 `~/.gtree/sim/devices`)里 ——
普通的 `xcrun simctl list` 看不到,要用 `xcrun simctl --set ~/.gtree/sim/devices list devices`。

- 清理:`xcrun simctl --set <目录> delete all`(只对这个目录用)并删掉 `<GTREE_SIM_DIR>/*.json`;`sim_build` 的缓存在 `~/Library/Caches/gtree/build/`。
- App 的 stdout / stderr(`sim_logs` 读的那份)在 `<GTREE_SIM_DIR>/logs/<udid>/<bundle id>.log`(上一次启动的是 `.prev.log`),只有经 gtree 启动的
  App 才有。`GTREE_SIM_DIR` 在 `/tmp` 下时,模拟器把它写进 `<设备组>/<udid>/data/tmp/…`。
- `sim_crashes` 读 `~/Library/Logs/DiagnosticReports/*.ips`(只读)。
- 量帧率:`cargo run --release -p gtree-sim --example seed_rate <udid>`。
- 测「下载 iOS 运行时」时别真去下载:`GTREE_SIM_DOWNLOAD_CMD="<脚本>"` 换成打印假进度的脚本(`…: 45.2% …`,用 `\r` 刷新);调试版的
  `GTREE_DEBUG_SIM_RUNTIMES=<json>` 代替 `simctl list runtimes -j` 的输出。
- 调试版模拟拖放安装:`GTREE_DEBUG_DROP="<秒>,<x>,<y>,<松手前停的毫秒>;<文件>"`(逻辑坐标,窗口 1280×800)。

| 环境变量 | 作用 |
|---|---|
| `GTREE_DB` | 账本位置(默认 `~/.gtree/gtree.db`);测试 / 截图时指向一份拷贝 |
| `GTREE_ASK_MODEL` | 「问」的分身用的模型(默认和对方会话一样;比如设 `haiku` 省钱) |
| `GTREE_CLAUDE_BIN` | 「问」的分身用的 `claude` 路径(没有 shell PATH 时用) |
| `GTREE_CODEX_BIN` / `GTREE_AGY_BIN` | `codex` / `agy` 的路径,优先于 PATH |
| `GTREE_AGY_CONFIG_DIR` | Antigravity 配置目录(默认 `~/.gemini/config`);测试时指向临时目录 |
| `GTREE_SIM_DIR` | 模拟器登记表(默认 `~/.gtree/sim`),设备组在其下 `devices/`;MCP 进程和界面要设成同一个 |
| `GTREE_SIM_BUILD_DIR` | `sim_build` 缓存根目录(默认 `~/Library/Caches/gtree/build`) |
| `GTREE_CRASH_DIR` | `sim_crashes` 读崩溃报告的目录(默认 `~/Library/Logs/DiagnosticReports`) |
| `GTREE_FORK` | gtree 给「问」的分身设的(分身不能再问别人,它的 hook 事件被忽略)。别手动设 |
| `GTREE_OPEN_SETTINGS` | 启动时打开设置:`general` / `agent`(旧名 `claude`)/ `remote` / `plugins` / `team` / `privacy` / `about`;`uninstall` 展开删除确认;`search:<词>` 预填搜索 |
| `GTREE_WINDOW_SIZE` | `<宽>x<高>`,主窗口初始大小(默认 1280×800) |
| `GTREE_LANG` | 界面语言(`en` / `ja` / `zh`) |

截 agent 集成相关的界面**一律用临时 HOME**,绝不对真实的 `~/.claude`、`~/.codex`、`~/.gemini` 装 / 卸:

```bash
H=$(mktemp -d); mkdir -p $H/.claude
HOME=$H GTREE_LANG=en GTREE_OPEN_SETTINGS=agent gtree --repo . --snapshot /tmp/claude-settings.png
HOME=$H gtree install-claude --no-mcp     # 想截「已安装」的样子
```

## 常驻开发窗口(`scripts/dev.sh`)

```bash
scripts/dev.sh --repo . --tab network   # 常驻的调试窗口;.rs / .svg / Cargo.toml 一改就重新编译、原地重启
scripts/dev.sh snap out.png             # 让正在跑的窗口截下自己(不需要屏幕录制权限)
```

GPUI 程序没法在运行中替换代码,所以「热更新」= 重新编译 + 重启,一般几秒。编译失败时保留旧窗口,错误在 `target/dev/build.log`。
改界面时一直开着它,别反复起实例再关。不带参数时 `dev.sh` 等于 `--repo <gtree 仓库>`;要看别的仓库就传 `--repo <目录>`。

**调试实例在后台启动**(`crates/gtree-ui/src/background.rs`):`dev.sh` 的窗口、`--snapshot` 实例和任何带 `GTREE_DEBUG_*` 启动的实例,
都不激活应用、不拿键盘焦点,并放在你最前面那个窗口的正下方。`GTREE_BACKGROUND=1` 强制后台(`dev.sh` 默认设上),`GTREE_BACKGROUND=0` 强制前台。
截图和模拟点击 / 按键照常可用;红绿灯是灰的、编辑器不画选区(窗口不在前台时的正常样子)。裸的调试二进制在 Dock 图标上带「DEV」角标。

## 启动参数(开发 / 截图)

```bash
gtree --repo . --tab network                         # 打开某个视图:ai / graph / diff / network(graph、diff 是「改动」里的两段;
                                                     # 旧名 overview / snapshot / timeline / file 都打开 ai)
gtree --tab network --select /path/to/worktree       # 在协作视图里预先选中一个 worktree
gtree --find workspace                               # 打开跨文件搜索并搜这个词
gtree --tab network --snapshot out.png [--snapshot-delay 8]   # 等几秒,截下自己的窗口存 PNG,然后退出
```

首次启动引导的开关:

| 环境变量 | 作用 |
|---|---|
| `GTREE_NO_ONBOARDING=1` | 不弹首次启动引导(开发 / CI) |
| `GTREE_FORCE_ONBOARDING=1` | 总是弹(`--snapshot` 下也弹);不记「看过了」 |
| `GTREE_ONBOARDING_PAGE=n` | 配合上一条,从第 n 页(1…6)开始 |
| `GTREE_THEME=light\|dark` | 强制深浅色(默认跟随系统) |
| `GTREE_REDUCE_MOTION=1` | 按「减少动态效果」处理:只淡入淡出,动图换成静帧 |

```bash
GTREE_FORCE_ONBOARDING=1 GTREE_ONBOARDING_PAGE=3 GTREE_LANG=ja GTREE_THEME=dark \
  gtree --snapshot onboarding-ja-dark-3.png --snapshot-delay 5
```

想看完整的首次启动流程又不动自己的 `~/.gtree`:`HOME=$(mktemp -d) gtree`。

**截图。** `--snapshot` 截的是 gtree **自己的窗口**,不需要屏幕录制权限(`screencapture` 没有这个权限时不报错,只拍到壁纸和菜单栏)。注意:

- 锁屏时截到的是一张白图(不报错)。
- 被其他窗口完全挡住、在别的桌面空间或在全屏 App 后面的窗口不会重画 —— 拿到的是第一帧(骨架 /「加载中」)。别急着下结论说数据没出来,先看日志;
  自动化检查优先用日志或文本导出,比如终端包的 `GPUI_TERM_DUMP`。
- `--snapshot` 截最大的那个可见窗口;调试版可设 `GTREE_SNAPSHOT_WINDOW=smallest` 截小的副窗口。
- `--snapshot` 实例里弹出 `window.prompt` 就退不出去;设 `GTREE_DEBUG_AUTOCONFIRM=1` 自动确认。

**调试版的输入模拟**(都在启动约 8 秒后开始;逻辑坐标,窗口 1280×800):

| 环境变量 | 作用 |
|---|---|
| `GTREE_DEBUG_MOUSE=<x>,<y>[,<秒>]` | 把鼠标移过去(看悬停提示) |
| `GTREE_DEBUG_CLICK=<x>,<y>;…` | 依次点击;还支持 `wait:<秒>`、`wheel:<x>,<y>,<dy>` / `wheel:<x>,<y>,<dx>,<dy>`、`drag:<x1>,<y1>,<x2>,<y2>`、`draghold:…` |
| `GTREE_DEBUG_KEYS=cmd-shift-p;m;enter` | 按键(可夹 `wait:<秒>`) |
| `GTREE_DEBUG_PANES=…` | 脚本化的分屏 / 终端操作,每步打一行 `pane-debug` 日志(如 `dump`、`input:<文字>`、`window:<路径>`、`shell:`、`agent:<provider>:<文字>`) |
| `GTREE_DEBUG_OPEN_FILE=<路径>` | 启动时打开一个文件 |
| `GTREE_DEBUG_START_ACTS="<worktree>:push;…"` | 替你按开始页的按钮(push / pull / rebase / remove / mr / changes / which / files)—— 用临时仓库 |
| `GTREE_DEBUG_AUTOCONFIRM=1` | 跳过确认框(文字照样写进日志) |
| `GTREE_RESTORE_SESSIONS=1` | 调试版也恢复上次的 agent 会话(配临时 HOME 和 PATH 里的假 `claude`) |

测试用的假 agent 在 `scripts/e2e/fakebin/`(假 `claude` 会写会话记录、调 hook、画输入框;它把逐字节输入按单字节解码,所以经 `GTREE_DEBUG_PANES`
打字时用 ASCII)。手机远程的端到端脚本(`scripts/e2e/convo.sh`、`scripts/e2e/phone.mjs`)见 [mobile.zh-CN.md](mobile.zh-CN.md#测试)。

## `gtree worktrees` —— 给脚本和工具用

结构化输出到 stdout;出错时写 stderr 并以非零退出。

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
      "branch": "feat/x",              // detached 时是 "(短 oid)"
      "head": "1dedf68",
      "detached": false,               // 判 detached 读这个,别解析 branch 里的括号
      "is_main_worktree": false,
      "is_default_branch": false,
      "is_locked": false,
      "dirty": true,
      "change_count": 3,
      "ahead": 1,                      // 相对上游;没有上游时为 0
      "behind": 0,
      "pushed": true,
      "merged": false,
      "merge_request": null
    }
  ]
}
```

- **`merged`** —— 已合并进主分支,**包括 squash 和 rebase 合并**(用试合并比对树 oid,见 `git_ops::is_merged`)。主分支本身和 detached 恒为
  `false` —— 用 `is_default_branch` / `detached` 区分,别读成「还没合」。
- **`pushed`** —— `origin/<branch>` 存在,看的是本地的远程跟踪引用,取决于最后一次 fetch。(没有上游时 `ahead`/`behind` 是 `0/0`,
  和「已推送且同步」看起来一样。)
- **`merge_request`** —— 目前恒为 `null`(git 没有 MR 的概念);先占位,以后补上时不用改 schema。

## `gtree claude-sessions` —— 本仓库的 Claude Code 历史会话

列出在本仓库**任一 worktree** 里跑过的会话,最近的在前。耗时和读取量打到 stderr,stdout 只有 JSON。

```bash
gtree claude-sessions | jq -r '.sessions[] | "\(.ended[:10])  \(.title)"'
gtree claude-sessions | jq '.sessions[] | select(.prompts < .total_prompts)'   # 只有一部分在本仓库里
```

```jsonc
{
  "repo": "/path/to/repo",
  "worktrees": ["/path/to/repo", "/path/to/wt-feature"],
  "projects_dir": "~/.claude/projects",
  "sessions": [
    {
      "session_id": "5f9d03b8-…",
      "file": "~/.claude/projects/-path-to-repo/5f9d03b8-….jsonl",
      "title": "Code diff 上下文显示",       // Claude Code 生成的标题,可能为 null
      "first_prompt": "这个代码 diff 应该…",  // 本仓库里的第一条真人提问,截断到 200 字
      "started": "2026-10-06T02:07:29.990Z",
      "ended": "2026-10-06T02:49:12.000Z",
      "branches": ["main"],                  // detached 时是 "HEAD"
      "cwds": ["/path/to/repo"],
      "prompts": 10,                         // 本仓库里的真人提问数
      "total_prompts": 10                    // 整个会话的真人提问数
    }
  ]
}
```

- **按每条记录的 `cwd` 归属**,不按 `~/.claude/projects/` 下的文件夹名:在别处启动、后来进了本仓库的会话也算,但只算在本仓库里的部分
  (只有 agent 进来干活时 `prompts` 可以是 0)。
- **真人提问**不含工具结果、`<task-notification>` 这类系统包装和中断提示;助手干活时插进来的消息算。
- 已删除的 worktree 查不到(它们已经不在 `git worktree list` 里)。
- 只读。Release 构建扫 600 MB 约 0.5 秒。
- `--search "<词> <词>"` 改为输出命中(`session_id` / `title` / `role` / `ts` / `line` / `snippet`),最近的在前,最多 200 条。规则同 AI 视图的搜索:
  所有词都要命中,英文不分大小写,只搜提问和回复。`line` 是 jsonl 文件里的行号(从 0 起)。

## `crates/gtree-ai`

一个直接调用模型的客户端原型(用 `GTREE_AI_*` 环境变量配置),没有用上:它不是 workspace 成员,gtree 里也没有地方调用它。
gtree 自己不调用模型接口 —— 调用的是 agent。

## 手机 App

手机远程的构建命令、测试和调试变量(网页、iOS App、`scripts/build-mobile-web.sh`、`scripts/build-mobile-ios.sh`、`scripts/mobile-native-setup.sh`)
见 [mobile.zh-CN.md](mobile.zh-CN.md#构建)。

## FAQ

**为什么不用 Tauri?** Tauri 把窗口材质接口(NSVisualEffectView / Mica)抽象掉了,做不了原生半透明;GPUI 直接调平台图形接口。

**为什么不用 gitoxide 的异步接口?** GPUI 的异步运行时是 async-std;在后台线程里经 `cx.background_executor()` 调 gitoxide 的同步接口更简单可控。
写操作调系统的 `git`(继承你的认证和 hook)。

**大仓库的 diff 性能?** `gtree-core::diff` 是纯 Rust、没有 FFI;大 diff 在后台线程算,界面显示加载状态。

**在 Claude Code 里 `cargo run` 起 gtree,AI 视图里的 claude 会以为自己是子会话吗?** 不会。Claude Code 会往子进程注入 `CLAUDECODE`、
`CLAUDE_CODE_*` 等标记(子 claude 继承后会关掉记录保存),它的设置还可能注入 `ANTHROPIC_*` 变量;gtree 启动时把它们清掉
(`main.rs` 的 `forget_parent_claude_session`)。

**调试窗口的截图是空的 / 停在第一帧。** 窗口被挡住、在别的桌面空间或在全屏 App 后面时,macOS 会暂停它的绘制。不是代码问题 —— 把窗口切到前面就好。
自动化检查别依赖截图,用日志或 `GPUI_TERM_DUMP` 这类文本导出。

**在 `vendor/gpui-base` 编译失败,报 `#[link_section = "__mod_init_func"] is not supported`。** 你的 cargo 对本地 crate 用了 Cranelift;
加 `CARGO_DEV_CRANELIFT=0` 构建。

**共用 `CARGO_TARGET_DIR` 时,刚写的代码报「找不到函数」。** 几个 worktree 共用一个 target 目录时,workspace 成员 crate 的产物会被互相复用。
`touch` 一下你改过的文件,逼它重新编译。

**怎么升级 gpui / gpui-component?** 两者都来自 crates.io,`Cargo.toml` 里用 `=` 精确锁版本。gpui-component 的每个版本只配一个 `gpui-pre` 快照
(配对写在它仓库根 `Cargo.toml` 的 `gpui = { package = "gpui-pre", version = "=x.y.z" }`),所以 `gpui` / `gpui_platform` / `gpui_component` /
`gpui_kit_assets` 要一起改。`vendor/gpui-base` 带两处小补丁(根 `Cargo.toml` 的 `[patch.crates-io]`,改处标着「gtree patch」):编辑器横向滚动宽度
按显示宽度算,以及 Markdown 代码块的横向滚动。升级时先看上游修没修(修了就删掉补丁);没修就把新版 gpui-base 源码拷进 `vendor/`、重新打上补丁,
并用 `cargo tree -d` 确认只剩一份 gpui-base。升级后每个视图都截图看一遍 —— 浮层、编辑器、终端和 Graph 画布最容易悄悄坏掉。

更多:架构 [architecture.zh-CN.md](architecture.zh-CN.md) · 界面 [ui.zh-CN.md](ui.zh-CN.md) · 现状 [status.zh-CN.md](status.zh-CN.md)。
