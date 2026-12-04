<div align="center">

<img src="assets/icons/logo-256.png" width="112" alt="gtree logo">

# gtree

**让 AI Agent 协同工作的一站式工具。**
撞车预警、委派要你点头、一个收件箱、每一轮都能退回、手机接着用 ——
支持 Claude Code、Codex、Antigravity。

[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/dobbylabhq/gtree-releases?label=release)](https://github.com/dobbylabhq/gtree-releases/releases/latest)
![Platform: macOS](https://img.shields.io/badge/platform-macOS%20(Apple%20Silicon)-lightgrey.svg)
![Rust](https://img.shields.io/badge/rust-nightly-orange.svg)

[官网](https://gtree.dobbylab.com) · [安装](#安装) · [从源码构建](#从源码构建) · [参与贡献](CONTRIBUTING.md) · [English](README.md)

<img src="docs/images/inbox-zh.webp" alt="gtree 的待处理:在等你的 agent、两条 worktree 都在改的文件、正在干活的 agent" width="900">

</div>

## 为什么做 gtree

在几个 Git worktree 里同时跑 AI 编程 agent(Claude Code、Codex、Antigravity)很快,直到两个 agent 改了同一个文件、
一个悄悄覆盖了另一个,或者某个 agent 卡在等你授权、而你正在看别处。gtree 就是让它们协同工作的地方:

- **动手之前就知道会撞车。** gtree 记着每条 worktree 里每个 agent 在改哪些文件。两个 agent 碰到同一个文件时,
  双方都会收到提醒、自己商量谁先改;侧栏上你也看得到。
- **一个「待处理」管所有在等你的事。** 所有项目里所有 agent 的授权请求、提问、出错都在一个列表里,另有系统通知和 Dock 角标。
- **委派要你点头。** agent 可以把活派给别的 worktree / agent,但要你批准才会开始。
- **每一轮都能反悔。** agent 的每一轮都存成检查点(不动你的分支和暂存区),任意一轮的文件一键恢复,以前的会话也能搜。
- **自带完整的 Git。** 以 worktree 为中心的侧栏、提交图、跨分支 Diff、暂存与部分提交、冲突处理、
  创建 MR、文件树与代码编辑器,内嵌终端里跑的是 agent 原版的命令行,不做任何改动。

<table>
  <tr>
    <td><img src="docs/images/start-page-overlap-zh.webp" alt="worktree 的开始页:1 个文件别处也在改"></td>
    <td><img src="docs/images/ai-turn-detail-zh.webp" alt="agent 的一轮:结论、改了哪些文件、恢复到这一轮"></td>
  </tr>
  <tr>
    <td align="center">每条 worktree 告诉你下一步该做什么</td>
    <td align="center">agent 的每一轮、它的改动,一键恢复</td>
  </tr>
</table>

## 支持的 agent

| Agent | 状态 |
|---|---|
| [Claude Code](https://docs.anthropic.com/en/docs/claude-code) | 已支持 |
| [Codex CLI](https://github.com/openai/codex) | 已支持 |
| [Antigravity CLI](https://antigravity.google)(`agy`) | 已支持 |

gtree 通过各家的 hook 和一个 MCP 服务(`gtree mcp`)接入,在**设置**里一键安装;只增删 agent 配置文件里自己的条目。

## 安装

**要求:** Apple Silicon 的 Mac。

```bash
curl -fsSL https://gtree.dobbylab.com/install.sh | bash
```

也可以在 [Releases](https://github.com/dobbylabhq/gtree-releases/releases/latest) 下载最新的 `.zip`。装好后会自动更新。

暂不支持 Linux 和 Windows。

## 从源码构建

**要求:** Rust(我们在 nightly 上开发,stable 未验证)、Xcode Command Line Tools、Git。

```bash
rustup default nightly
xcode-select --install

git clone https://github.com/dobbylabhq/gtree.git
cd gtree
cargo run -p gtree-ui -- --repo /path/to/a/git/repo
```

| 要做什么 | 命令 |
|---|---|
| 运行 | `cargo run -p gtree-ui -- --repo <路径>` |
| 测核心库(快,不含界面) | `cargo test -p gtree-core` |
| 全部测试 | `cargo test` |
| Release 构建 | `cargo build --release -p gtree-ui` |
| 打包成 `.app` | `scripts/bundle-macos.sh` |

从源码编的版本 bundle id 是 `com.dobbylab.gtree.dev`,不会自动更新。详见 [docs/development.zh-CN.md](docs/development.zh-CN.md)。

## 目录结构

```
crates/
  gtree-core     只管 Git(读用 gitoxide,写调 git 命令行)
  gtree-net      跨项目的 agent 网络:谁在哪干活、问 / 留话 / 委派、MCP 服务
  gtree-ui       桌面应用(GPUI):状态 Entity 与视图
  gpui-term      内嵌终端:alacritty_terminal + GPUI 绘制
  gtree-remote   手机远程访问(端到端加密)
  gtree-sim      iOS 模拟器集成
  gtree-dnssd    局域网发现
mobile/          手机端界面
push-relay/      无状态推送转发服务(Cloudflare Worker),可以自建
vendor/          打过补丁的 gpui-base(见 NOTICE.md)
```

分层规则:`gtree-core` → `gtree-net` → `gtree-ui/state` → `gtree-ui/views`,视图不直接调 Git。详见 [docs/architecture.zh-CN.md](docs/architecture.zh-CN.md)。

## 文档

| 文档 | 内容 |
|---|---|
| [docs/architecture.zh-CN.md](docs/architecture.zh-CN.md) | crate 划分、数据流、提交图 / 文件监听 / agent 接入的原理 |
| [docs/ui.zh-CN.md](docs/ui.zh-CN.md) | 各界面与交互 |
| [docs/status.zh-CN.md](docs/status.zh-CN.md) | 已经做好的功能 |
| [docs/development.zh-CN.md](docs/development.zh-CN.md) | 环境、构建、子命令、FAQ |
| [docs/agent-network.zh-CN.md](docs/agent-network.zh-CN.md) | 跨项目的 agent 网络 |
| [docs/handoff.zh-CN.md](docs/handoff.zh-CN.md) | 任务在 agent 之间交接 |
| [docs/mobile.zh-CN.md](docs/mobile.zh-CN.md) | 手机远程访问 |
| [docs/comparison.zh-CN.md](docs/comparison.zh-CN.md) | 和同类工具的对比 |

文档默认是英文,同名的 `*.zh-CN.md` 是中文版。

## 参与贡献

欢迎提 bug、建议和 PR。请先读 [CONTRIBUTING.md](CONTRIBUTING.md),并遵守[行为准则](CODE_OF_CONDUCT.md)。

发现安全问题请不要开公开 issue,见 [SECURITY.md](SECURITY.md)。

## 许可证

gtree 按 [GNU AGPL v3.0](LICENSE) 授权。可以使用、修改、再分发,商用也可以,但要遵守 AGPL:
分发或通过网络提供的版本要公开源码。想闭源使用(做进不公开源码的产品等),可以购买商业授权,见 [COMMERCIAL.md](COMMERCIAL.md)。

DobbyLab 另提供可选的托管服务 —— 我们运营的中继(不用自己开 Cloudflare 账号)、托管的团队档、私有部署支持。
软件本身没有任何功能需要它们,不想用也不影响上面任何一项。见 [COMMERCIAL.md](COMMERCIAL.md#托管服务)。

第三方组件与商标见 [NOTICE.md](NOTICE.md)。

## 致谢

gtree 基于 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)、
[gpui-component](https://github.com/longbridge/gpui-component)、
[gitoxide](https://github.com/GitoxideLabs/gitoxide)、
[alacritty_terminal](https://github.com/alacritty/alacritty) 和 [Lucide](https://lucide.dev) 图标构建。
