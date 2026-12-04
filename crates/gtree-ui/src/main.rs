mod agent_args;
mod agent_providers;
mod alert;
mod antigravity_integration;
mod app;
mod background;
mod capture;
mod claude_integration;
mod cli_install;
mod editor_ops;
mod codex_integration;
mod recent;
mod remote;
mod fuzzy;
mod hook_kit;
mod i18n;
mod keep_awake;
mod notify;
mod open_projects;
mod open_request;
mod plugins;
mod prefs;
mod state;
mod syntax;
mod telemetry;
mod trash;
mod uninstall;
mod updater;
mod views;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 发给 agent 的文字(hook 注入、MCP 返回、留言)按界面语言二选一:中文界面中文,其余英文。
    // 放在所有子命令之前 —— agent-event / edit-guard / session-context / mcp 都会产出给 agent 的话
    gtree_net::set_english(i18n::lang() != i18n::Lang::Zh);

    // 子命令:`gtree snapshot` —— 供 AI 工具(Claude Code)的 hook 调用,
    // 记录当前工作区一轮快照(headless,不开窗口)。
    if args.get(1).map(String::as_str) == Some("snapshot") {
        std::process::exit(run_snapshot(&args[2..]));
    }

    // 子命令:`gtree agent-event` —— 供 agent hook 调用,从 stdin 读事件 JSON,
    // 更新该 worktree 的 agent 状态(工作台卡片实时显示"它在干嘛")。
    if args.get(1).map(String::as_str) == Some("agent-event") {
        std::process::exit(run_agent_event(&args[2..]));
    }

    // 子命令:`gtree install-agent <id> [--no-mcp]` / `uninstall-agent <id> [--no-mcp]` —— 通用 Agent 集成入口
    if matches!(args.get(1).map(String::as_str), Some("install-agent" | "uninstall-agent")) {
        std::process::exit(run_agent_integration(&args[1..]));
    }
    // 子命令:`gtree install-antigravity [--no-mcp]` / `uninstall-antigravity [--no-mcp]` —— Antigravity 快捷入口
    if matches!(args.get(1).map(String::as_str), Some("install-antigravity" | "uninstall-antigravity")) {
        let mut forwarded = vec![
            if args[1] == "install-antigravity" { "install-agent".to_string() } else { "uninstall-agent".to_string() },
            "antigravity".to_string(),
        ];
        forwarded.extend_from_slice(&args[2..]);
        std::process::exit(run_agent_integration(&forwarded));
    }
    // 子命令:`gtree install-codex [--no-mcp]` / `gtree uninstall-codex [--no-mcp]` —— Codex 集成(B3)
    if matches!(args.get(1).map(String::as_str), Some("install-codex" | "uninstall-codex")) {
        std::process::exit(run_codex_integration(&args[1..]));
    }
    if args.get(1).map(String::as_str) == Some("install-claude") {
        std::process::exit(run_install_claude(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("uninstall-claude") {
        std::process::exit(run_uninstall_claude(&args[2..]));
    }
    // 子命令:`gtree install-cli [--auto]` / `gtree uninstall-cli` —— 系统终端里的 gtree 命令(见 cli_install.rs)。
    // 安装脚本装完 .app 跑 `install-cli --auto`(只装一次,用户卸过就不装回去)
    if matches!(args.get(1).map(String::as_str), Some("install-cli" | "uninstall-cli")) {
        std::process::exit(run_cli_command(&args[1..]));
    }

    // 子命令:`gtree worktrees` —— 把 workspace 的 worktree/分支状态吐成 JSON,
    // 供外部程序(脚本、其他工具、agent)读取。
    if args.get(1).map(String::as_str) == Some("worktrees") {
        std::process::exit(run_worktrees(&args[2..]));
    }

    // 子命令:`gtree claude-sessions` —— 本仓库(含全部 worktree)的 Claude Code 历史会话
    if args.get(1).map(String::as_str) == Some("claude-sessions") {
        std::process::exit(run_claude_sessions(&args[2..]));
    }

    // 子命令:`gtree mcp` —— 给 agent 的 MCP 服务(stdio):看别处的 agent 在干什么、问它们
    if args.get(1).map(String::as_str) == Some("mcp") {
        std::process::exit(gtree_net::mcp::serve());
    }

    // 子命令:`gtree call <工具> 键=值 …` —— 在命令行(插件脚本里)调 gtree 给 agent 的工具
    if args.get(1).map(String::as_str) == Some("call") {
        std::process::exit(gtree_net::mcp::cli_call(&args[2..]));
    }

    // 子命令:`gtree handoff <agent> [--note "…"] [--task <id>] [--force]` —— 换个 agent 接着做这条线上的事(handoff.md)。
    // gtree 界面开着:弹决策卡、在界面里开标签;没开:在当前终端就地 exec 目标 agent,首句是交接包
    if args.get(1).map(String::as_str) == Some("handoff") {
        std::process::exit(run_handoff(&args[2..]));
    }

    // 子命令:`gtree deps` —— 项目之间的依赖(自动识别 + 手动声明)
    if args.get(1).map(String::as_str) == Some("deps") {
        std::process::exit(run_deps(&args[2..]));
    }

    // 子命令:`gtree checkpoint` —— agent-event 在每轮结束时放到后台跑:记一轮 + 打检查点
    if args.get(1).map(String::as_str) == Some("checkpoint") {
        std::process::exit(run_checkpoint(&args[2..]));
    }

    // 子命令:`gtree team-sync <仓库>` —— 立即推自己进行中的改动、拉队友的(调试 / 手测用;平时随拉取自动做)
    if args.get(1).map(String::as_str) == Some("team-sync") {
        let dir = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| ".".into()));
        let pushed = gtree_net::team::publish_all(&dir);
        let fetched = gtree_net::team::fetch(&dir);
        println!("推送: {pushed:?}  拉取: {:?}", fetched.map_err(|e| e.to_string()));
        let mates = gtree_net::team::teammates(&dir, gtree_net::ledger::now_secs());
        gtree_net::team::write_cache(&dir, &mates);
        for t in &mates {
            println!("{} / {} · {} 个文件", t.name, t.branch, t.files.len());
        }
        for c in gtree_net::team::collisions(&dir, &mates) {
            let place = if c.same_place { "同一处" } else { "同一文件" };
            println!("撞车({place}): {} 也在改 {} 的{}", c.teammate.name, c.path, gtree_net::team::describe_lines(&c.theirs));
        }
        for m in gtree_net::team::inbox(&dir) {
            // 只打印谁、多少字:原文要用户在确认框里看过才给 AI(这个命令 AI 也能跑)
            println!("留言(未处理): {} <{}> · {} 字 · 编号 {}", m.from_name, m.from_email, m.text.chars().count(), m.id);
        }
        // 链路计时:每条留言在这台电脑上经过的各段(发件方只有 sent,收件方有 received / delivered | dismissed)
        let log = gtree_net::team::read_log(&dir);
        let mut ids: Vec<&String> = log.iter().map(|(id, _, _)| id).collect();
        ids.dedup();
        for id in ids {
            let sent: i64 = id.split('-').next().and_then(|t| t.parse().ok()).unwrap_or(0);
            let stages: Vec<String> = log
                .iter()
                .filter(|(i, _, _)| i == id)
                .map(|(_, st, ts)| format!("{st} +{}s", ts - sent))
                .collect();
            println!("链路 {id}: {}", stages.join(" → "));
        }
        std::process::exit(0);
    }

    // 子命令:`gtree team-tell <仓库> <队友> <话>` —— 给队友留一句话(调试 / 手测用;平时由 AI 的 tell 发)
    if args.get(1).map(String::as_str) == Some("team-tell") {
        let (dir, to, text) = (args.get(2).cloned().unwrap_or_default(), args.get(3).cloned().unwrap_or_default(), args[4..].join(" "));
        match gtree_net::team::send_message(std::path::Path::new(&dir), &to, &text, "", "", gtree_net::ledger::now_secs()) {
            Ok(m) => println!("已发出 {}", m.id),
            Err(e) => println!("没发出去: {e:#}"),
        }
        std::process::exit(0);
    }

    // 子命令:`gtree session-context [--agent <id>] [--event <事件>]` —— SessionStart hook 调用,把「别处有谁在干活」注入新会话。
    // 和 edit-guard 一样:任何输入、任何内部错误(含 panic)下都只输出一份该 agent 合格的响应、返回 0
    if args.get(1).map(String::as_str) == Some("session-context") {
        let rest = args[2..].to_vec();
        if std::panic::catch_unwind(move || run_session_context(&rest)).is_err() {
            println!("{}", hook_pass(&args[2..], "SessionStart"));
        }
        std::process::exit(0);
    }

    // 子命令:`gtree edit-guard [--agent <id>] [--event <事件>]` —— PreToolUse / PostToolUse / Stop hook 调用。
    // 任何输入下都输出该 agent、该事件下合格的 JSON(解析不了 / 出错 / panic 时是放行响应)、返回 0
    if args.get(1).map(String::as_str) == Some("edit-guard") {
        use std::io::Read;
        let mut raw = String::new();
        let _ = std::io::stdin().read_to_string(&mut raw);
        let agent = arg_value(&args[2..], "--agent");
        let event = arg_value(&args[2..], "--event");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        // 和队友改到同一处时,确认框里给人看的那句按界面语言
        gtree_net::team::set_human_text(|name, path, lines| {
            let t = &crate::i18n::t().network;
            (t.team_same_line)(name, path, &(t.team_lines)(lines))
        });
        gtree_net::team::set_preview_text(|name, email, n, head| (crate::i18n::t().network.msg_preview)(name, email, n, head));
        let out = std::panic::catch_unwind(|| gtree_net::guard::run_with(&raw, now, agent.as_deref(), event.as_deref()))
            .unwrap_or_else(|_| hook_pass(&args[2..], event.as_deref().unwrap_or("")));
        println!("{out}");
        std::process::exit(0);
    }

    if matches!(args.get(1).map(String::as_str), Some("--help" | "-h" | "help")) {
        print_help();
        std::process::exit(0);
    }

    // `gtree <路径>[:行[:列]] …`(像 `code`):交给开着的界面,没开就拉起来再交;本进程不留在终端上。
    // `--repo` 这类 `-` 开头的启动开关、不带参数(Finder / Dock 启动)照旧直接起界面
    if open_request::is_open_invocation(&args[1..]) {
        std::process::exit(open_request::run_cli(&args[1..]));
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("gtree=debug".parse().unwrap())
                // 终端冻 / 解冻回滚(gpui-term)
                .add_directive("gpui_term=info".parse().unwrap()),
        )
        .init();

    forget_parent_claude_session();
    app::run();
}

/// `gtree snapshot [--repo <path>] [--label <text>]`
fn run_snapshot(args: &[String]) -> i32 {
    let mut repo: Option<std::path::PathBuf> = None;
    let mut label = String::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--repo" => repo = it.next().map(std::path::PathBuf::from),
            "--label" => label = it.next().cloned().unwrap_or_default(),
            _ => {}
        }
    }
    let repo = repo
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();

    match gtree_core::snapshot::record(&repo, &label) {
        Ok(Some(rec)) => {
            // 真正记录了新一轮 → 推送系统通知,带 worktree 名 + 改动描述
            let desc = if label.trim().is_empty() {
                (i18n::t().timeline.notify_changed)(rec.changed as u32)
            } else {
                (i18n::t().timeline.notify_label)(label.trim(), rec.changed as u32)
            };
            println!(
                "gtree: [{}] snapshot recorded ({}/{} rounds) — {desc}",
                rec.worktree,
                rec.rounds,
                gtree_core::snapshot::MAX_ROUNDS
            );
            notify::osascript(&format!("gtree · {}", rec.worktree), &desc);
            0
        }
        Ok(None) => {
            // 与上一轮相同,已去重,不打扰
            println!("gtree: no change since last snapshot, skipped");
            0
        }
        Err(e) => {
            eprintln!("gtree: snapshot failed: {e}");
            1
        }
    }
}

/// 子命令一览。加这个是因为子命令散在 `main` 里、外面看不见,
/// 想知道有什么只能翻源码。随界面语言(`GTREE_LANG` 可覆盖)。
fn print_help() {
    print!("{}", i18n::t().claude.cli_help);
}

/// `gtree worktrees [--repo <path>]` —— 把 workspace 里每个 worktree 的分支状态
/// 打成 JSON 输出到 stdout,给外部程序消费。
///
/// 字段的取值边界写在 `worktree_json` 上;这里只负责取数与拼装。
/// **JSON 在这一层手工拼**,不给 core 的结构体加 `derive(Serialize)` ——
/// 那些类型是跨层传递的内存结构,一旦挂上序列化就等于对外承诺了字段名,
/// 内部重命名会变成破坏性改动(见 CLAUDE.md 的分层规则)。
fn run_worktrees(args: &[String]) -> i32 {
    let mut repo: Option<std::path::PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--repo" => repo = it.next().map(std::path::PathBuf::from),
            other => {
                eprintln!("gtree: 未知参数 {other};用法: gtree worktrees [--repo <path>]");
                return 2;
            }
        }
    }
    let start = repo
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();

    let root = match gtree_core::worktree::discover_workspace_root(&start) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("gtree: 这里不是 git 仓库({e})");
            return 1;
        }
    };
    let worktrees = match gtree_core::worktree::list_worktrees(&root) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("gtree: 读取 worktree 失败: {e}");
            return 1;
        }
    };

    let default_branch = gtree_core::git_ops::default_branch(&root);
    // 逐个 worktree 问,而不是 `merged_refs` 那样把仓库里所有分支都算一遍 ——
    // 后者在 350 个分支的仓库要 7 秒,而这里真正要答的只有几个分支。
    let items: Vec<serde_json::Value> = worktrees
        .iter()
        .map(|w| worktree_json(w, &default_branch))
        .collect();

    let out = serde_json::json!({
        "repo": root.to_string_lossy(),
        "default_branch": default_branch,
        "generated_at": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        "worktrees": items,
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    0
}

/// `gtree claude-sessions [--repo <path>]` —— 列出在本仓库任一 worktree 里发生过的
/// Claude Code session(JSON,最近的在前)。JSON 同样在这一层手工拼,理由见 `run_worktrees`。
///
/// 归属按 jsonl 里逐条记录的 `cwd`,所以从上级目录启动、中途进入本仓库的 session
/// 也在内;`prompts < total_prompts` 表示这个 session 只有一部分发生在本仓库。
/// 已删除的 worktree 不在 `git worktree list` 里,它们的 session 目前查不到。
fn run_claude_sessions(args: &[String]) -> i32 {
    let mut repo: Option<std::path::PathBuf> = None;
    let mut query: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--repo" => repo = it.next().map(std::path::PathBuf::from),
            "--search" => query = it.next().cloned(),
            other => {
                eprintln!(
                    "gtree: 未知参数 {other};用法: gtree claude-sessions [--repo <path>] [--search <关键词>]"
                );
                return 2;
            }
        }
    }
    let start = repo
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let root = match gtree_core::worktree::discover_workspace_root(&start) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("gtree: 这里不是 git 仓库({e})");
            return 1;
        }
    };
    let roots: Vec<std::path::PathBuf> = match gtree_core::worktree::list_worktrees(&root) {
        Ok(w) => w.into_iter().map(|w| w.path).collect(),
        Err(e) => {
            eprintln!("gtree: 读取 worktree 失败: {e}");
            return 1;
        }
    };
    let Some(dir) = gtree_core::SessionIndex::default_projects_dir() else {
        eprintln!("gtree: 找不到 HOME,无法定位 ~/.claude/projects");
        return 1;
    };

    let t = std::time::Instant::now();
    // 读界面存的磁盘缓存再增量补读(只读不写:这里只收 Claude 的,写回去会冲掉缓存里 Codex 的那部分)
    let mut index = gtree_core::SessionIndex::new(&dir);
    if let Some(cache) = gtree_core::SessionIndex::default_cache_path() {
        index = index.with_cache(cache);
    }
    let stats = index.refresh();
    eprintln!(
        "gtree: 扫描 {} 个文件 / {:.1} MB,用时 {:.2?}",
        stats.files_read,
        stats.bytes_read as f64 / 1e6,
        t.elapsed()
    );

    if let Some(q) = query {
        let t = std::time::Instant::now();
        let hits = index.search(&roots, &q, 200);
        eprintln!("gtree: 搜索「{q}」命中 {} 条,用时 {:.2?}", hits.len(), t.elapsed());
        let items: Vec<serde_json::Value> = hits
            .iter()
            .map(|h| {
                serde_json::json!({
                    "session_id": h.session_id,
                    "file": h.file.to_string_lossy(),
                    "title": h.title,
                    "role": match h.role {
                        gtree_core::Role::User => "user",
                        gtree_core::Role::Assistant => "assistant",
                    },
                    "ts": h.ts,
                    "line": h.line,
                    "snippet": h.snippet,
                })
            })
            .collect();
        let out = serde_json::json!({ "repo": root.to_string_lossy(), "query": q, "hits": items });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
        return 0;
    }

    let sessions = index.sessions_under(&roots);

    let items: Vec<serde_json::Value> = sessions
        .iter()
        .map(|s| {
            serde_json::json!({
                "session_id": s.session_id,
                "file": s.file.to_string_lossy(),
                "title": s.title,
                "first_prompt": s.first_prompt,
                "started": s.started,
                "ended": s.ended,
                "branches": s.branches,
                "cwds": s.cwds.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
                "last_cwd": s.last_cwd.as_ref().map(|p| p.to_string_lossy()),
                "prompts": s.prompts,
                "total_prompts": s.total_prompts,
            })
        })
        .collect();
    let out = serde_json::json!({
        "repo": root.to_string_lossy(),
        "worktrees": roots.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        "projects_dir": dir.to_string_lossy(),
        "sessions": items,
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    0
}

/// 单个 worktree 的 JSON。字段语义:
///
/// - `branch` / `detached`:detached HEAD 时 `branch` 是 `(短oid)` 这种显示用字符串,
///   不是分支名 —— 用 `detached` 判断,别去解析括号。
/// - `pushed`:`origin/<branch>` 存在。看的是本地远程跟踪引用,**取决于最后一次
///   fetch** —— 在意时效就先 fetch。
/// - `merged`:已合并进主分支。**覆盖 squash 与 rebase 合并**(core 用试合并比对
///   树 oid,不只是查祖先)。主分支自身与 detached 恒为 `false` —— 「合并进主分支」
///   对它们没有意义,用 `is_default_branch` 区分,不要读成「还没合」。
/// - `merge_request`:恒 `null`。git 里没有 MR 这个概念,要拿真实状态得问托管平台
///   (GitLab/GitHub API)。字段先占位,免得以后补上时调用方要改 schema。
fn worktree_json(w: &gtree_core::WorktreeInfo, default_branch: &str) -> serde_json::Value {
    let detached = w.is_detached;
    let is_default = !detached && w.branch == default_branch;
    let is_merged =
        !detached && !is_default && gtree_core::git_ops::is_merged(&w.path, &w.branch);

    serde_json::json!({
        "name": w.name,
        "path": w.path.to_string_lossy(),
        "branch": w.branch,
        "head": w.head,
        "detached": detached,
        "is_main_worktree": w.is_main,
        "is_default_branch": is_default,
        "is_locked": w.is_locked,
        "dirty": w.is_dirty,
        "change_count": w.change_count,
        "ahead": w.ahead,
        "behind": w.behind,
        "pushed": !detached && gtree_core::git_ops::has_remote_branch(&w.path, &w.branch),
        "merged": is_merged,
        "merge_request": serde_json::Value::Null,
    })
}

/// `gtree agent-event` —— 从 stdin 读一条 agent hook 事件 JSON,更新该 worktree 的
/// agent 状态。
///
/// **这个函数永远返回 0**。它跑在 agent 的 hook 里,任何非零退出或 stderr 噪音都
/// 可能打断用户正在进行的对话 —— 观测工具把被观测者搞挂是不可接受的。
fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

/// hook 子命令出错时的兜底输出:`--agent` 那家、`event`(`--event` 优先)下合格的放行响应。
fn hook_pass(args: &[String], event: &str) -> String {
    let agent = arg_value(args, "--agent").unwrap_or_default();
    let event = arg_value(args, "--event").unwrap_or_else(|| event.to_string());
    gtree_core::hook_adapter::adapter_for(&agent).pass_response(&event).to_string()
}

fn run_agent_event(args: &[String]) -> i32 {
    use std::io::Read;

    let mut raw = String::new();
    if std::io::stdin().read_to_string(&mut raw).is_err() || raw.trim().is_empty() {
        return 0;
    }
    // 「问」分叉出来的分身在对方的 worktree 里跑,它的事件要是算数,会把对方卡片上的
    // 状态和会话 id 盖掉(下次再问就问到分身头上了)
    if gtree_net::ask::inside_fork() {
        return 0;
    }
    // 哪家 agent 的 hook(Codex 带 `--agent codex`,Antigravity 带 `--agent antigravity`,Claude 老脚本不带 = 自动嗅探)
    let agent_flag = arg_value(args, "--agent");
    let Ok(mut ev) = gtree_core::agent::parse_hook_payload_for(&raw, agent_flag.as_deref()) else {
        return 0;
    };
    // 开在 gtree 内嵌终端里的会话:记下是哪个 tab,关 tab 时好清掉它的状态
    ev.tab = std::env::var(gtree_core::agent::TAB_ENV).unwrap_or_default();
    if let Some(a) = agent_flag {
        ev.agent = a;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let ledger = record_event_in_ledger(&ev, now);
    // 改文件的:记下哪个会话改了哪个文件(edit-guard 据此提醒同一工作区的其他会话)
    gtree_net::guard::record_event(&ev, now);
    // 这一轮做完:跟它商量过谁先改的会话,自动告诉它们「做完了、改了哪些」
    gtree_net::guard::on_stop(&ev, now);
    // 每轮结束:记一轮 + 打检查点(要 hash 改动的文件),放后台进程,不拖住 Claude 这一轮
    if ev.event == "Stop" && !ev.session_id.is_empty() {
        let v = serde_json::from_str::<serde_json::Value>(&raw).ok();
        let field = |k: &str| v.as_ref().and_then(|v| v.get(k)).and_then(|t| t.as_str()).unwrap_or_default().to_string();
        // Codex 的 Stop 直接带这一轮最后的回复;transcript 路径已经由 HookAdapter 统一解码进 ev.transcript
        let reply: String = field("last_assistant_message").chars().take(4000).collect();
        spawn_checkpoint(&ev.cwd, &ev.session_id, &ev.transcript, &reply);
    }

    // 写会话状态(cwd 不是仓库 / 无工作目录:静默忽略)。
    // 这里不发通知:「在等你」只由开着的 gtree 界面发(views/agent_watch.rs)。以前界面没开时这里用
    // osascript 兜底,结果用户 ⌘Q 退了 gtree、在别的终端用 Claude Code,做完还被「gtree · xxx」打扰 ——
    // hook 是全局装的,退出了 gtree 就该安静
    let state = gtree_core::agent::apply_event(&ev, now).ok().flatten();

    // 交接(handoff.md):会话挂任务(新建 / `GTREE_TASK` / resume 沿用)、P1 认出的中断记进任务时间线。
    // 只在这几个低频事件上做(一次按会话查索引 + 一两条写入);PreToolUse 这些高频事件不碰
    if matches!(ev.event.as_str(), "SessionStart" | "UserPromptSubmit" | "StopFailure") {
        if let Some(ledger) = &ledger {
            let workdir = gtree_net::look::workdir_of(&ev.cwd).unwrap_or_else(|| ev.cwd.clone());
            gtree_net::handoff::on_hook(ledger, &ev, &workdir, state.as_ref(), gtree_net::handoff::env_task(), now);
        }
    }

    // 每轮的记录与检查点在上面 Stop 时另起进程做(spawn_checkpoint),时间线 tab 显示。
    // 以前这里还记一轮旧版快照,和检查点重复,已去掉
    0
}

/// `gtree install-agent <id> [--no-mcp]` / `gtree uninstall-agent <id> [--no-mcp]`
fn run_agent_integration(args: &[String]) -> i32 {
    let Some(env) = claude_integration::Env::current() else {
        eprintln!("HOME not set");
        return 1;
    };
    let install = args.first().map(String::as_str) == Some("install-agent");
    let Some(id) = args.get(1).map(String::as_str) else {
        let ids: Vec<&str> = agent_providers::init_registry().all().into_iter().map(|p| p.id()).collect();
        eprintln!("用法: gtree {} <{}> [--no-mcp]", args[0], ids.join("|"));
        return 2;
    };
    let Some(provider) = agent_providers::init_registry().get(id) else {
        let ids: Vec<&str> = agent_providers::init_registry().all().into_iter().map(|p| p.id()).collect();
        eprintln!("未知 agent: {id} (可选: {})", ids.join(", "));
        return 2;
    };
    let Some(integration) = provider.integration() else {
        eprintln!("{} 暂不支持 hook/MCP 集成", provider.name());
        return 1;
    };
    let mcp = !args.iter().any(|a| a == "--no-mcp");
    let t = &i18n::t().claude;
    if install {
        match integration.install(&env, mcp) {
            Ok(Some(manual)) => {
                eprintln!("{}", (t.agent_mcp_manual)(provider.name(), &manual));
                println!("{}", (t.agent_installed)(provider.name()));
                0
            }
            Ok(None) => {
                println!("{}", (t.agent_installed)(provider.name()));
                0
            }
            Err(e) => {
                eprintln!("{}", (t.agent_failed)(provider.name(), &e));
                1
            }
        }
    } else {
        match integration.uninstall(&env, mcp) {
            Ok(()) => {
                println!("{}", (t.agent_uninstalled)(provider.name()));
                0
            }
            Err(e) => {
                eprintln!("{}", (t.agent_failed)(provider.name(), &e));
                1
            }
        }
    }
}

/// `gtree install-codex` / `uninstall-codex`:装 / 卸 Codex 集成(hook + 信任 + MCP)。
fn run_codex_integration(args: &[String]) -> i32 {
    let Some(env) = claude_integration::Env::current() else {
        eprintln!("HOME not set");
        return 1;
    };
    let mcp = !args.iter().any(|a| a == "--no-mcp");
    let rep = if args[0] == "install-codex" {
        codex_integration::install(&env, mcp)
    } else {
        codex_integration::uninstall(&env, mcp)
    };
    let t = &i18n::t().claude;
    if let Some(e) = &rep.error {
        eprintln!("{}", (t.codex_failed)(e));
        return 1;
    }
    if let Some(Err(manual)) = &rep.mcp {
        eprintln!("{}", (t.codex_mcp_manual)(manual));
    }
    println!("{}", if args[0] == "install-codex" { t.codex_installed } else { t.codex_uninstalled });
    0
}

/// `gtree install-cli [--auto]` / `gtree uninstall-cli`。`--auto`:自动安装语义(只装一次,装过 / 卸过就什么都不做),
/// 给安装脚本用;不带就是手动装(同设置里的按钮)。
fn run_cli_command(args: &[String]) -> i32 {
    let s = &i18n::t().settings;
    let Some(env) = cli_install::Env::current() else {
        eprintln!("{}", (s.cli_failed)("HOME"));
        return 1;
    };
    if args[0] == "uninstall-cli" {
        cli_install::mark_handled(&env);
        return match cli_install::uninstall(&env) {
            Ok(()) => {
                println!("{}", s.cli_uninstalled_note);
                0
            }
            Err(e) => {
                eprintln!("{}", (s.cli_failed)(&e.to_string()));
                1
            }
        };
    }
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let res = if args.iter().any(|a| a == "--auto") {
        match cli_install::auto_install(&env, &exe) {
            Some(r) => r,
            None => return 0,
        }
    } else {
        cli_install::mark_handled(&env);
        cli_install::install(&env, &exe)
    };
    match res {
        Ok(m) => {
            let (msg, at) = match &m {
                cli_install::Method::Symlink(p) => (s.cli_auto_note, p),
                cli_install::Method::Profile(p) => (s.cli_auto_note_profile, p),
            };
            println!("{msg} ({})", at.display());
            0
        }
        Err(e) => {
            eprintln!("{}", (s.cli_failed)(&e.to_string()));
            1
        }
    }
}

/// `gtree install-claude [--dir <path>] [--no-mcp]` —— 安装 Claude Code 集成(幂等)。
/// 不给 `--dir` 就用记录里的位置(默认 `~/.claude/gtree`),关掉的 hook 保持关闭。
fn run_install_claude(args: &[String]) -> i32 {
    let t = &i18n::t().claude;
    let Some(env) = claude_integration::Env::current() else {
        eprintln!("{}", (t.cli_failed)(t.fail_no_home));
        return 1;
    };
    let mut opts = claude_integration::InstallOpts::from_record(&env, true);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-mcp" => opts.mcp = false,
            "--dir" => match it.next() {
                Some(d) => opts.dir = absolute(d),
                None => {
                    eprintln!("{}", t.cli_install_usage);
                    return 2;
                }
            },
            _ => {
                eprintln!("{}", t.cli_install_usage);
                return 2;
            }
        }
    }
    let rep = claude_integration::install(&env, &opts);
    print_report(&rep);
    if let Some(f) = &rep.failure {
        eprintln!("{}", (t.cli_failed)(&claude_integration::describe_failure(f)));
        return 1;
    }
    println!("{}", (t.cli_installed)(&opts.dir.to_string_lossy()));
    println!("{}", t.cli_restart);
    0
}

/// `gtree uninstall-claude [--no-mcp]` —— 删掉 gtree 的 hook 条目(含旧安装位置的)、脚本、MCP。
fn run_uninstall_claude(args: &[String]) -> i32 {
    let t = &i18n::t().claude;
    let Some(env) = claude_integration::Env::current() else {
        eprintln!("{}", (t.cli_failed)(t.fail_no_home));
        return 1;
    };
    let mut mcp = true;
    for a in args {
        match a.as_str() {
            "--no-mcp" => mcp = false,
            _ => {
                eprintln!("{}", t.cli_uninstall_usage);
                return 2;
            }
        }
    }
    let rep = claude_integration::uninstall(&env, mcp);
    print_report(&rep);
    if let Some(f) = &rep.failure {
        eprintln!("{}", (t.cli_failed)(&claude_integration::describe_failure(f)));
        return 1;
    }
    println!("{}", t.cli_uninstalled);
    0
}

fn print_report(rep: &claude_integration::Report) {
    for s in &rep.steps {
        println!("  · {}", claude_integration::describe_step(s));
    }
}

/// 相对路径按当前目录补全(`--dir ./hooks`),顺带去掉 `.` 段。
fn absolute(p: &str) -> std::path::PathBuf {
    let p = std::path::PathBuf::from(p);
    let p = if p.is_absolute() { p } else { std::env::current_dir().map(|c| c.join(&p)).unwrap_or(p) };
    p.components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect()
}

/// 起一个和 hook 脱离的后台进程打检查点:新进程组、标准输入输出全关,hook 自己立刻返回。
fn spawn_checkpoint(cwd: &std::path::Path, session: &str, transcript: &str, reply: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(workdir) = gtree_net::look::workdir_of(cwd) else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["checkpoint", "--session", session, "--transcript", transcript, "--reply", reply])
        .arg("--workdir")
        .arg(&workdir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let _ = cmd.spawn();
}

/// `gtree checkpoint --workdir <w> --session <s> [--transcript <jsonl>]`:记一轮 + 打检查点。
/// 提问从账本的事件流水里取(UserPromptSubmit 存的是完整原文)。顺带清掉 30 天前的会话。
fn run_checkpoint(args: &[String]) -> i32 {
    let get = |k: &str| args.iter().skip_while(|a| *a != k).nth(1).cloned().unwrap_or_default();
    let (workdir, session, transcript) = (std::path::PathBuf::from(get("--workdir")), get("--session"), get("--transcript"));
    if session.is_empty() || !workdir.is_dir() {
        return 0;
    }
    let prompt = gtree_net::ledger::Ledger::open_default()
        .ok()
        .and_then(|l| l.recent_events(Some(&workdir), 200).ok())
        .and_then(|evs| evs.into_iter().find(|e| e.session == session && e.kind == "UserPromptSubmit"))
        .map(|e| e.prompt)
        .unwrap_or_default();
    let tr = (!transcript.is_empty()).then(|| std::path::PathBuf::from(&transcript));
    let reply = get("--reply");
    let _ = gtree_net::memory::record_turn(&workdir, &session, &prompt, tr.as_deref(), Some(reply.as_str()));
    // 委派开出来的标签做完一轮:发起方没在等的话主动告诉它(hook 环境里带着 GTREE_TAB,这个后台进程继承了)
    if let Ok(tab) = std::env::var(gtree_core::agent::TAB_ENV) {
        let reply_text = if reply.is_empty() {
            tr.as_deref().and_then(gtree_net::memory::last_assistant_text).unwrap_or_default()
        } else {
            reply.clone()
        };
        gtree_net::orchestrate::on_delegated_turn_done(&tab, &workdir, &reply_text);
    }
    // 开了「让队友看到」的仓库:这一轮的改动顺手推上去(走网络,所以在这个后台进程里做)
    let _ = gtree_net::team::publish(&workdir);
    gtree_net::memory::prune(30);
    0
}

/// 把 hook 事件追加进跨项目账本(agent 的 `history` 工具、协作图读它)。
/// 尽力而为:账本打不开就算了,绝不影响 hook 本身。
fn record_event_in_ledger(ev: &gtree_core::agent::HookEvent, now: i64) -> Option<gtree_net::ledger::Ledger> {
    let Some((_, detail)) = gtree_core::agent::phase_of(ev).or_else(|| (ev.event == "SessionEnd").then(|| (Default::default(), String::new()))) else {
        return None;
    };
    let workdir = gtree_net::look::workdir_of(&ev.cwd).unwrap_or_else(|| ev.cwd.clone());
    if let Ok(ledger) = gtree_net::ledger::Ledger::open_default() {
        if let Ok(root) = gtree_core::worktree::discover_workspace_root(&workdir) {
            let _ = ledger.upsert_project(&root);
        }
        let _ = ledger.record_event(&gtree_net::ledger::EventRow {
            ts: now,
            session: ev.session_id.clone(),
            workdir,
            kind: ev.event.clone(),
            detail,
            prompt: if ev.event == "UserPromptSubmit" { ev.prompt.clone() } else { String::new() },
        });
        return Some(ledger);
    }
    None
}

/// `gtree session-context [--agent <id>]`:SessionStart hook 调用。经 `gtree_core::hook_adapter`
/// 解码入参、再编码成对应 agent 认得的响应 JSON。任何情况下都输出合法 JSON。
fn run_session_context(args: &[String]) {
    use std::io::Read;
    use gtree_core::hook_adapter::{resolve_adapter, HookReply};

    let agent_flag = arg_value(args, "--agent");
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        println!("{}", hook_pass(args, "SessionStart"));
        return;
    };
    let adapter = resolve_adapter(agent_flag.as_deref(), &v);
    let ev = adapter.decode(&v);

    let ctx = (|| {
        if gtree_net::ask::inside_fork() {
            return None;
        }
        let ledger = gtree_net::ledger::Ledger::open_default().ok()?;
        if let Ok(root) = gtree_core::worktree::discover_workspace_root(&ev.cwd) {
            let _ = ledger.upsert_project(&root);
        }
        let projects: Vec<_> = ledger.projects().ok()?.into_iter().filter(|p| p.root.exists()).collect();
        let deps = ledger.deps().unwrap_or_default();
        let now = gtree_net::ledger::now_secs();
        let workdir = gtree_net::look::workdir_of(&ev.cwd).unwrap_or_else(|| ev.cwd.clone());
        let progress = gtree_net::memory::last_progress(&ledger, &workdir, &ev.session_id, now);
        let ctx = gtree_net::look::session_context(&projects, &deps, &ev.cwd, &ev.session_id, now, progress);
        // 队友(别的电脑上)正在改、还没推送的;这个仓库里可以复用的 worktree
        let parts: Vec<String> = [ctx, gtree_net::team::session_summary(&workdir, now), gtree_net::look::reusable_note(&ev.cwd)]
            .into_iter()
            .flatten()
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    })();
    let reply = ctx.map(HookReply::Context).unwrap_or(HookReply::Pass);
    println!("{}", adapter.encode("SessionStart", reply));
}

/// `gtree handoff <agent> [--note "…"] [--task <id>] [--force]`。
///
/// 任务从调用方会话(在 agent 里跑的:`CLAUDE_CODE_SESSION_ID` 等)或当前目录最近动过的任务推断。
/// 界面开着 → 走 gui.sock(同 `gtree call`),用户在决策卡上点头后在界面里开标签;
/// 界面没开 → 先打印两行给人看,再在**当前终端**就地 exec 目标 agent(首句 = 交接包,环境带 `GTREE_TASK`)。
/// 这条命令是用户自己敲的,就地起不再另外确认;原 agent 还在干活时停下来说明(`--force` 照样交)。
fn run_handoff(args: &[String]) -> i32 {
    use gtree_net::handoff::{self, Prep};
    use gtree_net::tr;
    let usage = || {
        eprintln!("usage: gtree handoff <agent> [--note \"...\"] [--task <id>] [--force]");
        2
    };
    let Some(to) = args.first().filter(|a| !a.starts_with('-')).map(|a| a.to_lowercase()) else { return usage() };
    let (mut note, mut task, mut force) = (String::new(), None, false);
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--note" => note = it.next().cloned().unwrap_or_default(),
            "--task" => task = it.next().and_then(|v| v.trim_start_matches('#').parse::<i64>().ok()),
            "--force" => force = true,
            _ => return usage(),
        }
    }
    let reg = agent_providers::init_registry();
    let Some(provider) = reg.get(&to) else {
        let ids: Vec<&str> = reg.all().into_iter().map(|p| p.id()).collect();
        eprintln!("{}", if gtree_net::en() { format!("Unknown agent: {to} (one of: {})", ids.join(", ")) } else { format!("没有这个 agent:{to}(可选:{})", ids.join("、")) });
        return 2;
    };
    let name = provider.name();
    let caller = gtree_net::mcp::Caller::from_env();
    let workdir = gtree_net::look::workdir_of(&caller.cwd);
    let ledger = match gtree_net::ledger::Ledger::open_default() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("gtree: {e:#}");
            return 1;
        }
    };
    let now = gtree_net::ledger::now_secs();
    let found = match handoff::resolve_task(&ledger, task, &caller.session, workdir.as_deref()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("gtree: {e:#}");
            return 1;
        }
    };
    let Some(t) = found else {
        // 没有之前的对话:直接起它(附言当第一句)
        println!("{}", if gtree_net::en() { format!("No earlier conversation here — starting {} fresh.", provider.binary_name()) } else { format!("没找到这里之前的对话,直接起 {}。", provider.binary_name()) });
        return exec_agent(provider, &caller.cwd, (!note.trim().is_empty()).then_some(note.as_str()), None);
    };
    // 界面开着:交给界面(决策卡里说清楚原 agent 还在干活,批准时界面先停下它)
    let gui_open = matches!(gtree_net::gui_rpc::call(&gtree_net::gui_rpc::Cmd::ListTabs), Ok(gtree_net::gui_rpc::Reply::Done { .. }));
    let ready = match handoff::prepare(&ledger, &t, &to, &note, &caller.session, force || gui_open, now) {
        Prep::Ready(r) => r,
        Prep::NeedsStop { owner, .. } => {
            let who = handoff::agent_name(&owner.agent);
            eprintln!(
                "{}",
                if gtree_net::en() {
                    format!("gtree: {who} is still working on this. Stop it first (press Esc in its terminal), then run this again — or add --force.")
                } else {
                    format!("gtree:{who} 还在做这件事。先停下它(在它的终端里按 Esc)再运行一次,或者加 --force。")
                }
            );
            return 2;
        }
    };
    let why = ready.interruption.as_ref().map(|i| handoff::reason_short(i, now));
    let from = ready.from_agent.clone();
    let line1 = match (gtree_net::en(), why) {
        (true, Some(w)) => format!("gtree: handing this over to {name} (was {from} · {w})"),
        (true, None) => format!("gtree: handing this over to {name} (was {from})"),
        (false, Some(w)) => format!("gtree:把这条线上的事交给 {name}(上一位 {from} · {w})"),
        (false, None) => format!("gtree:把这条线上的事交给 {name}(上一位 {from})"),
    };
    println!("{line1}");
    if gui_open {
        let origin = gtree_net::gui_rpc::Origin {
            session: caller.session.clone(),
            place: t.workdir.display().to_string(),
            cwd: caller.cwd.clone(),
            pid: std::process::id(),
            depth: gtree_net::gui_rpc::own_depth(),
        };
        let no = std::sync::atomic::AtomicBool::new(false);
        return match handoff::run_via_gui(&ready, &note, origin, &no) {
            Ok((_, agent)) => {
                let n = reg.get(&agent).map(|p| p.name()).unwrap_or(name);
                println!("{}", if gtree_net::en() { format!("Opened a {n} tab for this line in gtree.") } else { format!("已在 gtree 里给这条线开了 {n} 标签。") });
                0
            }
            Err(e) => {
                eprintln!("gtree: {e:#}");
                1
            }
        };
    }
    println!("{}", tr(&format!("正在启动 {},它已经知道做到哪了。", provider.binary_name()), &format!("Starting {} — it already knows where things stand.", provider.binary_name())));
    // 先记账本再 exec(exec 之后就回不来了);新会话的 SessionStart 带着 GTREE_TASK 来挂上
    let _ = handoff::commit(&ledger, &ready.task, &to, &note, now);
    drop(ledger);
    exec_agent(provider, &t.workdir, Some(&ready.brief), Some(t.id))
}

/// 在当前终端就地起 agent(替换掉 gtree 这个进程)。只在 exec 失败时返回。
fn exec_agent(provider: &dyn agent_providers::AgentProvider, cwd: &std::path::Path, prompt: Option<&str>, task: Option<i64>) -> i32 {
    use std::io::Write;
    provider.before_spawn(cwd);
    let argv = provider.exec_argv(prompt);
    let _ = std::io::stdout().flush();
    let mut cmd = std::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]).current_dir(cwd);
    if let Some(id) = task {
        cmd.env(gtree_core::task::TASK_ENV, id.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        eprintln!("gtree: {} {e}", argv[0]);
        1
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(s) => s.code().unwrap_or(0),
            Err(e) => {
                eprintln!("gtree: {} {e}", argv[0]);
                1
            }
        }
    }
}

/// `gtree deps [--json]`:列出已登记项目之间的依赖(先重新识别一遍)。
/// `gtree deps add <从> <到> [说明]` / `gtree deps rm <从> <到>`:手动声明 / 删除。
fn run_deps(args: &[String]) -> i32 {
    let mut ledger = match gtree_net::ledger::Ledger::open_default() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("gtree: 打不开账本: {e:#}");
            return 1;
        }
    };
    for p in recent::load() {
        let _ = ledger.upsert_project(&p);
    }
    let projects: Vec<_> = ledger.projects().unwrap_or_default().into_iter().filter(|p| p.root.exists()).collect();
    let find = |s: &str| -> Option<std::path::PathBuf> {
        let p = std::path::Path::new(s);
        if p.is_dir() {
            return gtree_core::worktree::discover_workspace_root(p).ok();
        }
        projects.iter().find(|pr| pr.name.eq_ignore_ascii_case(s)).map(|pr| pr.root.clone())
    };
    match args.first().map(String::as_str) {
        Some("add") | Some("rm") => {
            let (Some(a), Some(b)) = (args.get(1).and_then(|s| find(s)), args.get(2).and_then(|s| find(s))) else {
                eprintln!("用法: gtree deps add <依赖方项目> <被依赖项目> [说明]   (项目名或路径)");
                return 2;
            };
            let r = if args[0] == "add" {
                let note = args.get(3).cloned().unwrap_or_else(|| "手动声明".into());
                ledger.upsert_project(&a).and_then(|_| ledger.upsert_project(&b)).and_then(|_| ledger.add_manual_dep(&a, &b, &note))
            } else {
                ledger.remove_manual_dep(&a, &b)
            };
            if let Err(e) = r {
                eprintln!("gtree: {e:#}");
                return 1;
            }
            0
        }
        _ => {
            gtree_net::refresh_deps(&mut ledger, &projects);
            let deps = ledger.deps().unwrap_or_default();
            if args.iter().any(|a| a == "--json") {
                let v: Vec<_> = deps
                    .iter()
                    .map(|e| serde_json::json!({
                        "from": e.from, "to": e.to, "kind": e.kind.as_str(), "via": e.via,
                    }))
                    .collect();
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                let cwd = std::env::current_dir().unwrap_or_default();
                println!("{}", gtree_net::mcp::project_deps(&projects, &deps, &cwd, Some("all")));
            }
            0
        }
    }
}

/// gtree 要是从某个 Claude Code 会话里启动的(开发时常见),会继承它注入的标记变量;
/// AI tab 的终端再起 claude,它就以为自己是那个会话的子会话 —— 实测会关掉记录保存
/// (「Transcript saving is off — inherited CLAUDE_CODE_CHILD_SESSION marker」)。
/// 这些变量只描述「父会话」,对 gtree 起的终端没有意义,一律清掉。
///
/// 父会话的 `ANTHROPIC_*`(认证、网关地址、模型)也要一起清:那多半是它 settings.json 的 `env`
/// 注入的(cc switch 切第三方供应商就写在那儿),不是用户 shell 的配置。留着的话 gtree 里每个终端的
/// claude 都用这份旧 token —— 之后 cc switch 切回官方订阅(删掉 `env`)也不管用,报 403 额度不足,
/// 自更新的重启还会一直把它传下去(2026-11-09 用户报过)。用户自己在 `.zshrc` 里设的不受影响:
/// 终端跑的是登录 shell,会重新读。只在确实是从 Claude Code 会话里启动时清,别处启动(终端里手动
/// export 后起 gtree)原样保留。
///
/// `CLAUDE_CODE_NO_FLICKER` 同理:旧版 gtree 往终端里注入过 `=0`(强制经典渲染),在那种终端里的会话中
/// 重启 gtree(脚本里 `open` 新版)会把它带进新进程,于是每个终端的 claude 都丢了全屏模式(2026-11-10 用户报过)。
/// 在起任何线程之前做(改环境变量与并发读不安全)。
fn forget_parent_claude_session() {
    let names: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .collect();
    for k in parent_session_vars(&names) {
        std::env::remove_var(k);
    }
}

/// 从继承来的变量名里挑出属于父 Claude Code 会话的那些(见 `forget_parent_claude_session`)。
fn parent_session_vars(names: &[String]) -> Vec<String> {
    const MARKERS: &[&str] = &[
        "CLAUDECODE",
        "CLAUDE_PID",
        "CLAUDE_EFFORT",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_CHILD_SESSION",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_SESSION_ATTENDED",
        "CLAUDE_CODE_EXECPATH",
        "CLAUDE_CODE_MESSAGING_SOCKET",
        "CLAUDE_CODE_MESSAGING_TOKEN",
    ];
    let from_session = names
        .iter()
        .any(|k| matches!(k.as_str(), "CLAUDECODE" | "CLAUDE_CODE_ENTRYPOINT"));
    names
        .iter()
        .filter(|k| {
            MARKERS.contains(&k.as_str()) || (from_session && (k.starts_with("ANTHROPIC_") || k.as_str() == "CLAUDE_CODE_NO_FLICKER"))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod parent_session_tests {
    use super::parent_session_vars;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn strips_injected_auth_when_launched_from_claude_session() {
        let got = parent_session_vars(&names(&[
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_MODEL",
            "CLAUDE_CODE_NO_FLICKER",
            "HOME",
            "PATH",
        ]));
        assert_eq!(
            got,
            names(&[
                "CLAUDECODE",
                "CLAUDE_CODE_SESSION_ID",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_BASE_URL",
                "ANTHROPIC_MODEL",
                "CLAUDE_CODE_NO_FLICKER",
            ])
        );
    }

    #[test]
    fn keeps_user_auth_when_not_from_claude_session() {
        let got = parent_session_vars(&names(&["ANTHROPIC_API_KEY", "CLAUDE_CODE_NO_FLICKER", "HOME"]));
        assert!(got.is_empty());
    }
}
