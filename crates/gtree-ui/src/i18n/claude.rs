//! Claude Code 集成:设置面板的分组、未连上时的提示条、`gtree install-claude` / `uninstall-claude` 的
//! 终端输出、`gtree --help`。

pub struct Claude {
    // ── 设置面板 ──
    pub status_installed: &'static str,
    pub status_not_installed: &'static str,
    pub status_needs_update: &'static str,
    pub why: &'static str,
    pub details_scripts: fn(&str) -> String,
    pub details_settings: fn(&str) -> String,
    pub details_mcp: &'static str,
    pub details_backup: fn(&str) -> String,
    pub details_exe: fn(&str) -> String,
    pub details_legacy: &'static str,
    pub hook_not_active: &'static str,
    pub btn_install: &'static str,
    pub btn_update: &'static str,
    pub btn_uninstall: &'static str,
    pub uninstall_confirm: &'static str,
    pub btn_confirm_uninstall: &'static str,
    pub location: &'static str,
    pub location_desc: &'static str,
    pub location_default: &'static str,
    pub btn_change_location: &'static str,
    pub btn_reveal: &'static str,
    pub choose_location: &'static str,
    pub hooks_title: &'static str,
    pub hooks_desc: &'static str,
    pub matcher_all: &'static str,
    pub hook_session_start: &'static str,
    pub hook_session_context: &'static str,
    pub hook_prompt: &'static str,
    pub hook_pre_tool: &'static str,
    pub hook_edit_guard: &'static str,
    pub hook_notification: &'static str,
    pub hook_stop: &'static str,
    pub hook_session_end: &'static str,
    pub off_session_start: &'static str,
    pub off_session_context: &'static str,
    pub off_prompt: &'static str,
    pub off_pre_tool: &'static str,
    pub off_edit_guard: &'static str,
    pub off_notification: &'static str,
    pub off_stop: &'static str,
    pub off_session_end: &'static str,
    pub mcp: &'static str,
    pub mcp_desc: &'static str,
    pub mcp_checking: &'static str,
    pub mcp_registered: &'static str,
    pub mcp_not_registered: &'static str,
    pub mcp_other_exe: &'static str,
    pub mcp_no_claude: &'static str,

    // ── 「需要更新」的原因 ──
    pub problem_exe_changed: fn(&str) -> String,
    pub problem_script_missing: &'static str,
    pub problem_script_outdated: &'static str,
    pub problem_new_hooks: &'static str,
    pub problem_entry_unexpected: &'static str,
    pub problem_stale_location: &'static str,
    pub problem_bad_settings: fn(&str) -> String,

    // ── toast ──
    pub toast_installed: &'static str,
    pub toast_uninstalled: &'static str,
    pub toast_moved: &'static str,
    pub toast_failed: &'static str,
    pub toast_restart: &'static str,

    // ── 未连上时的提示条 ──
    pub hint_not_installed: &'static str,
    pub hint_needs_update: &'static str,
    pub hint_open_settings: &'static str,

    // ── 每一步做了什么(CLI / toast 共用) ──
    pub step_scripts: fn(&str) -> String,
    /// (settings.json 路径, 现有条目数, 删掉的旧条目数, 备份路径(可能为空))
    pub step_settings: fn(&str, usize, usize, &str) -> String,
    pub step_removed_scripts: fn(&str) -> String,
    pub step_legacy_prompt: fn(&str) -> String,
    pub step_mcp_registered: &'static str,
    pub step_mcp_removed: &'static str,
    pub step_mcp_no_claude: fn(&str) -> String,
    pub step_mcp_failed: fn(&str) -> String,

    // ── 失败 ──
    pub fail_no_home: &'static str,
    pub fail_unsafe_path: fn(&str) -> String,
    pub fail_create_dir: fn(&str, &str) -> String,
    pub fail_write_script: fn(&str, &str) -> String,
    pub fail_bad_settings: fn(&str, &str) -> String,
    pub fail_write_settings: fn(&str, &str) -> String,
    pub fail_write_claude_md: fn(&str, &str) -> String,

    // ── CLI ──
    pub cli_installed: fn(&str) -> String,
    pub cli_uninstalled: &'static str,
    pub cli_restart: &'static str,
    pub cli_failed: fn(&str) -> String,
    pub cli_install_usage: &'static str,
    pub cli_uninstall_usage: &'static str,
    pub cli_help: &'static str,
    // `gtree <路径>`(交给开着的界面)
    pub open_bad_flag: fn(&str) -> String,
    pub open_missing: fn(&str) -> String,
    pub open_failed: &'static str,
    pub open_timeout: &'static str,
    // ── Codex 集成(B3)
    pub codex_title: &'static str,
    pub codex_desc: &'static str,
    pub codex_connect: &'static str,
    pub codex_disconnect: &'static str,
    pub codex_repair: &'static str,
    pub codex_on: &'static str,
    pub codex_off: &'static str,
    pub codex_needs_update: &'static str,
    pub codex_bad_file: fn(&str) -> String,
    pub codex_trust_note: &'static str,
    pub codex_installed: &'static str,
    pub codex_uninstalled: &'static str,
    pub codex_failed: fn(&str) -> String,
    pub codex_mcp_manual: fn(&str) -> String,
    // ── 通用多 Agent 集成(连接 / 断开 / 未安装时一键下载安装) ──
    pub agent_desc: fn(&str) -> String,
    pub agent_connect: fn(&str) -> String,
    pub agent_not_installed: &'static str,
    pub agent_install_cli: &'static str,
    pub agent_docs: &'static str,
    pub agent_installed: fn(&str) -> String,
    pub agent_uninstalled: fn(&str) -> String,
    pub agent_failed: fn(&str, &str) -> String,
    pub agent_mcp_manual: fn(&str, &str) -> String,
}

impl Claude {
    /// hook 的作用说明 + 关掉后的影响(按 `HookSpec::id`)。
    pub fn hook(&self, id: &str) -> (&'static str, &'static str) {
        match id {
            "SessionStart" => (self.hook_session_start, self.off_session_start),
            "SessionStart.context" => (self.hook_session_context, self.off_session_context),
            "UserPromptSubmit" => (self.hook_prompt, self.off_prompt),
            "PreToolUse" => (self.hook_pre_tool, self.off_pre_tool),
            "PreToolUse.guard" => (self.hook_edit_guard, self.off_edit_guard),
            "Notification" => (self.hook_notification, self.off_notification),
            "Stop" => (self.hook_stop, self.off_stop),
            _ => (self.hook_session_end, self.off_session_end),
        }
    }
}

pub const EN: Claude = Claude {
    status_installed: "Connected",
    status_not_installed: "Not connected",
    status_needs_update: "Needs repair",
    why: "Once connected, gtree sees whether each Claude Code session is working, waiting for you or idle; every turn is saved automatically so you can roll back; and AIs can ask each other for help. gtree only adds a few entries of its own to Claude Code's settings — you can disconnect any time.",
    details_scripts: |d| format!("Writes three small scripts (agent-hook.sh, session-context.sh, edit-guard.sh) into {d}."),
    details_settings: |p| {
        format!(
            "Adds gtree's own hook entries to {p}. The file is backed up first (settings.json.gtree.bak); \
             only gtree's entries are touched — yours and other tools' stay as they are."
        )
    },
    details_mcp: "Registers an MCP server named gtree (user scope) through the claude command.",
    details_backup: |p| format!("Last backup: {p}"),
    details_exe: |x| format!("The scripts call this gtree: {x}"),
    details_legacy: "An old gtree-snapshot block is still in ~/.claude/CLAUDE.md; installing removes it (only that block).",
    hook_not_active: "Not active — click Update",
    btn_install: "Connect Claude Code",
    btn_update: "Repair",
    btn_uninstall: "Disconnect",
    uninstall_confirm: "After disconnecting, gtree can't see Claude Code's status and stops saving each turn. gtree itself and your data stay.",
    btn_confirm_uninstall: "Disconnect",
    location: "Install location",
    location_desc: "Where the hook scripts live. Changing it moves them and updates settings.json.",
    location_default: "default",
    btn_change_location: "Change…",
    btn_reveal: "Show in Finder",
    choose_location: "Choose",
    hooks_title: "Hooks",
    hooks_desc: "Turning one off removes its entry from settings.json; it stays off when you reinstall.",
    matcher_all: "all",
    hook_session_start: "A session starts — it shows up in the sidebar.",
    hook_session_context: "A session starts — tells it who else is working elsewhere.",
    hook_prompt: "You send a prompt — shows it as working and keeps the prompt for AI turns.",
    hook_pre_tool: "It edits files or runs commands — shows what it's changing.",
    hook_notification: "It waits for your permission — sends a notification.",
    hook_stop: "A turn ends — back to idle; records the turn and a checkpoint in AI turns.",
    hook_session_end: "A session ends — clears its card.",
    off_session_start: "Off: a session only shows up after its first prompt.",
    off_session_context: "Off: new sessions won't know what other agents are doing.",
    off_prompt: "Off: the sidebar won't show it working, and AI turns lose your prompts.",
    off_pre_tool: "Off: cards won't show which file is being edited or which command runs.",
    off_notification: "Off: no notification and no \"waiting for you\" state when Claude needs permission.",
    off_stop: "Off: turns aren't recorded in AI turns, and the sidebar stays busy after a turn ends.",
    off_session_end: "Off: cards of closed sessions linger until they expire.",
    mcp: "MCP server",
    mcp_desc: "Lets agents look at and ask each other (who_is_working, ask …).",
    mcp_checking: "Checking…",
    mcp_registered: "Registered",
    mcp_not_registered: "Not registered",
    mcp_other_exe: "Registered with another gtree",
    mcp_no_claude: "claude command not found",

    problem_exe_changed: |x| format!("The scripts point to another gtree ({x})."),
    problem_script_missing: "A hook script is missing.",
    problem_script_outdated: "The hook scripts are from another gtree version.",
    problem_entry_unexpected: "A hook you turned off is still in settings.json.",
    problem_stale_location: "settings.json still has entries from a previous install location.",
    problem_bad_settings: |e| format!("settings.json can't be read ({e})."),

    toast_installed: "Claude Code connected",
    toast_uninstalled: "Claude Code disconnected",
    toast_moved: "Install location changed",
    toast_failed: "Claude Code connection: something went wrong",
    toast_restart: "Restart running Claude Code sessions once and they'll show up.",

    hint_not_installed: "Claude Code isn't connected — connect it to see whether each session is working, waiting for you or idle, and to save every turn automatically.",
    hint_needs_update: "The Claude Code connection needs repair — session status may have stopped updating.",
    hint_open_settings: "Settings",

    step_scripts: |d| format!("Hook scripts → {d}"),
    step_settings: |p, n, r, b| {
        let mut s = format!("{p}: {n} gtree hook entries");
        if r > 0 {
            s.push_str(&format!(" ({r} old removed)"));
        }
        if !b.is_empty() {
            s.push_str(&format!(", backup: {b}"));
        }
        s
    },
    step_removed_scripts: |d| format!("Removed gtree's scripts from {d}"),
    step_legacy_prompt: |p| format!("Removed the old gtree-snapshot block from {p}"),
    step_mcp_registered: "MCP server registered (user scope, name: gtree)",
    step_mcp_removed: "MCP server removed",
    step_mcp_no_claude: |c| format!("claude command not found — run it yourself: {c}"),
    step_mcp_failed: |e| format!("Registering the MCP server failed: {e}"),

    fail_no_home: "HOME isn't set.",
    fail_unsafe_path: |p| format!("Unsupported path (must be absolute, without \" $ ` \\): {p}"),
    fail_create_dir: |p, e| format!("Couldn't create {p}: {e}"),
    fail_write_script: |p, e| format!("Couldn't write {p}: {e}"),
    fail_bad_settings: |p, e| format!("{p} isn't valid JSON ({e}). Fix it first — gtree won't overwrite it."),
    fail_write_settings: |p, e| format!("Couldn't write {p}: {e}"),
    fail_write_claude_md: |p, e| format!("Couldn't write {p}: {e}"),

    cli_installed: |d| format!("gtree: Claude Code integration installed ({d})"),
    cli_uninstalled: "gtree: Claude Code integration removed",
    cli_restart: "Restart your Claude Code sessions: the sidebar then shows each worktree's agent live, \
                  and you get a notification when one needs permission.",
    cli_failed: |m| format!("gtree: failed — {m}"),
    cli_install_usage: "Usage: gtree install-claude [--dir <path>] [--no-mcp]",
    cli_uninstall_usage: "Usage: gtree uninstall-claude [--no-mcp]",
    cli_help: "gtree — a worktree-native Git GUI

Usage:
  gtree [--repo <path>] [--tab <view>]       Open the app; views: overview graph diff timeline file ai network
  gtree <path>[:line[:col]] …               Open a folder / file in gtree (in the running window if there is one);
                                             `gtree .` opens the current folder. Settings → Install \"gtree\" command
  gtree worktrees [--repo <path>]            Print worktree and branch status (JSON)
  gtree snapshot [--repo <p>] [--label <t>]  (legacy) Record a working-tree snapshot; replaced by AI turn checkpoints
  gtree claude-sessions [--repo <path>] [--search <q>]  Claude Code sessions of this repo / search them (JSON)
  gtree agent-event                          Read an agent hook event from stdin (called by the hook)
  gtree install-claude [--dir <p>] [--no-mcp]  Install the Claude Code integration (hooks + MCP);
                                             easier from Settings → Claude Code integration
  gtree uninstall-claude [--no-mcp]          Remove the Claude Code integration
  gtree install-cli | uninstall-cli          Put the \"gtree\" command on the terminal's PATH / take it off
  gtree deps [--json]                        Dependencies between projects (detected + declared)
  gtree deps add|rm <project> <depends-on> [note]  Declare / remove a dependency
  gtree mcp                                  MCP server for agents (look at / ask other agents)
  gtree session-context                      For the SessionStart hook: inject other agents' activity
  gtree --help                               Show this help\n",
    open_bad_flag: |f| format!("gtree: unknown option {f} (see gtree --help)"),
    open_missing: |p| format!("gtree: no such file or folder: {p}"),
    open_failed: "gtree: couldn't start gtree",
    open_timeout: "gtree: gtree didn't respond. If an older gtree is running, quit it and try again.",
    problem_new_hooks: "A new gtree check isn't installed yet (before an AI edits a file, see whether another session in the same worktree just changed it).",
    hook_edit_guard: "When the file it's about to edit was just changed by another session in the same worktree, remind it to re-read first (a reminder, never a block).",
    off_edit_guard: "When off: two sessions in the same worktree can silently overwrite each other's edits to the same file.",
    codex_title: "Codex",
    codex_desc: "Connect Codex too and gtree sees its sessions the same way: what each one is doing, when it needs you, \
                 and the agents warn each other before editing the same file.",
    codex_connect: "Connect Codex",
    codex_disconnect: "Disconnect",
    codex_repair: "Reconnect",
    codex_on: "Connected",
    codex_off: "Not connected",
    codex_needs_update: "Needs reconnecting",
    codex_bad_file: |p| format!("Can't read {p}, so nothing was changed. Fix the file and try again."),
    codex_trust_note: "Adds gtree's own entries to ~/.codex/hooks.json and marks them as trusted, so you don't have to approve them in /hooks. \
                       Restart open Codex sessions to pick it up.",
    codex_installed: "Codex connected. Restart open Codex sessions to pick it up.",
    codex_uninstalled: "Codex disconnected.",
    codex_failed: |e| format!("Couldn't connect Codex: {e}"),
    codex_mcp_manual: |c| format!("Codex wasn't found, so its gtree tools weren't added. Run this once Codex is installed: {c}"),
    agent_desc: |name| format!("Connect {name} so gtree tracks its sessions, sends notifications, and warns before editing the same file."),
    agent_connect: |name| format!("Connect {name}"),
    agent_not_installed: "Not installed on this machine",
    agent_install_cli: "Install",
    agent_docs: "Docs",
    agent_installed: |name| format!("{name} connected. Restart open {name} sessions to pick it up."),
    agent_uninstalled: |name| format!("{name} disconnected."),
    agent_failed: |name, e| format!("Couldn't update {name}: {e}"),
    agent_mcp_manual: |name, c| format!("{name} wasn't found, so its gtree tools weren't added. Run this once installed: {c}"),
};

pub const JA: Claude = Claude {
    status_installed: "接続済み",
    status_not_installed: "未接続",
    status_needs_update: "修復が必要",
    why: "接続すると、各 Claude Code セッションが作業中か、あなたを待っているか、手が空いているかが gtree で分かります。毎ターン自動で保存されるので元に戻せますし、AI 同士で相談もできます。Claude Code の設定に gtree 用の項目を少し追加するだけで、いつでも解除できます。",
    details_scripts: |d| format!("{d} に小さなスクリプトを 3 つ書き込みます(agent-hook.sh、session-context.sh、edit-guard.sh)。"),
    details_settings: |p| {
        format!(
            "{p} に gtree 自身のフックを追加します。書き込む前にバックアップ(settings.json.gtree.bak)を取り、\
             触るのは gtree のエントリだけです。あなたや他のツールのエントリはそのまま残ります。"
        )
    },
    details_mcp: "claude コマンドで gtree という名前の MCP サーバーを登録します(ユーザー単位)。",
    details_backup: |p| format!("直近のバックアップ:{p}"),
    details_exe: |x| format!("スクリプトが呼び出す gtree:{x}"),
    details_legacy: "~/.claude/CLAUDE.md に古い gtree-snapshot の段落が残っています。インストール時にその段落だけを削除します。",
    hook_not_active: "無効 — 「更新」を押してください",
    btn_install: "Claude Code に接続",
    btn_update: "修復",
    btn_uninstall: "接続を解除",
    uninstall_confirm: "解除すると、gtree は Claude Code の状態が分からなくなり、毎ターンの保存も止まります。gtree 本体とデータは残ります。",
    btn_confirm_uninstall: "解除",
    location: "インストール先",
    location_desc: "フックのスクリプトを置く場所。変えるとスクリプトを移し、settings.json も書き換えます。",
    location_default: "既定",
    btn_change_location: "変更…",
    btn_reveal: "Finder で表示",
    choose_location: "選択",
    hooks_title: "フック",
    hooks_desc: "オフにしたフックは settings.json から外し、再インストール後もオフのままです。",
    matcher_all: "すべて",
    hook_session_start: "セッション開始時 — サイドバーに表示します。",
    hook_session_context: "セッション開始時 — 他の場所で誰が作業中かを伝えます。",
    hook_prompt: "プロンプト送信時 — 「作業中」を表示し、「AI の各ターン」用に質問を残します。",
    hook_pre_tool: "ファイル編集・コマンド実行時 — 何を変更しているかを表示します。",
    hook_notification: "承認待ちのとき — 通知を送ります。",
    hook_stop: "ターン終了時 — 待機に戻し、そのターンとチェックポイントを「AI の各ターン」に記録します。",
    hook_session_end: "セッション終了時 — カードを片付けます。",
    off_session_start: "オフ:最初のプロンプトまでセッションが表示されません。",
    off_session_context: "オフ:新しいセッションが他のエージェントの状況を知りません。",
    off_prompt: "オフ:サイドバーに「作業中」が出ず、「AI の各ターン」に質問が残りません。",
    off_pre_tool: "オフ:どのファイルを編集中か、どのコマンドを実行中かが出ません。",
    off_notification: "オフ:Claude が承認を求めても通知も「あなた待ち」表示も出ません。",
    off_stop: "オフ:ターンが「AI の各ターン」に記録されず、終わってもサイドバーが作業中のままです。",
    off_session_end: "オフ:閉じたセッションのカードが期限切れまで残ります。",
    mcp: "MCP サーバー",
    mcp_desc: "エージェント同士が互いを見て質問できます(who_is_working、ask など)。",
    mcp_checking: "確認中…",
    mcp_registered: "登録済み",
    mcp_not_registered: "未登録",
    mcp_other_exe: "別の gtree で登録済み",
    mcp_no_claude: "claude コマンドが見つかりません",

    problem_exe_changed: |x| format!("スクリプトが別の gtree を指しています({x})。"),
    problem_script_missing: "フックのスクリプトが見つかりません。",
    problem_script_outdated: "フックのスクリプトが別のバージョンのものです。",
    problem_entry_unexpected: "オフにしたフックが settings.json に残っています。",
    problem_stale_location: "settings.json に以前のインストール先のエントリが残っています。",
    problem_bad_settings: |e| format!("settings.json を読めません({e})。"),

    toast_installed: "Claude Code に接続しました",
    toast_uninstalled: "Claude Code との接続を解除しました",
    toast_moved: "インストール先を変更しました",
    toast_failed: "Claude Code との接続:操作が完了しませんでした",
    toast_restart: "実行中の Claude Code セッションは一度開き直すと表示されます。",

    hint_not_installed: "Claude Code に接続されていません —— 接続すると各セッションが作業中か、あなたを待っているか、手が空いているかが分かり、毎ターン自動で保存されます。",
    hint_needs_update: "Claude Code との接続に修復が必要です —— セッションの状態が更新されていない可能性があります。",
    hint_open_settings: "設定",

    step_scripts: |d| format!("フックのスクリプト → {d}"),
    step_settings: |p, n, r, b| {
        let mut s = format!("{p}:gtree のフック {n} 件");
        if r > 0 {
            s.push_str(&format!("(古いもの {r} 件を削除)"));
        }
        if !b.is_empty() {
            s.push_str(&format!("、バックアップ:{b}"));
        }
        s
    },
    step_removed_scripts: |d| format!("{d} から gtree のスクリプトを削除しました"),
    step_legacy_prompt: |p| format!("{p} から古い gtree-snapshot の段落を削除しました"),
    step_mcp_registered: "MCP サーバーを登録しました(ユーザー単位、名前:gtree)",
    step_mcp_removed: "MCP サーバーを削除しました",
    step_mcp_no_claude: |c| format!("claude コマンドが見つかりません。手動で実行してください:{c}"),
    step_mcp_failed: |e| format!("MCP サーバーの登録に失敗しました:{e}"),

    fail_no_home: "HOME が設定されていません。",
    fail_unsafe_path: |p| format!("使えないパスです(絶対パスで、\" $ ` \\ を含まないこと):{p}"),
    fail_create_dir: |p, e| format!("{p} を作成できません:{e}"),
    fail_write_script: |p, e| format!("{p} に書き込めません:{e}"),
    fail_bad_settings: |p, e| format!("{p} が正しい JSON ではありません({e})。gtree は上書きしないので、先に直してください。"),
    fail_write_settings: |p, e| format!("{p} に書き込めません:{e}"),
    fail_write_claude_md: |p, e| format!("{p} に書き込めません:{e}"),

    cli_installed: |d| format!("gtree:Claude Code 連携をインストールしました({d})"),
    cli_uninstalled: "gtree:Claude Code 連携を削除しました",
    cli_restart: "Claude Code のセッションを再起動すると、サイドバーに各 worktree のエージェントが\
                  リアルタイムで表示され、承認が必要なときに通知が届きます。",
    cli_failed: |m| format!("gtree:失敗しました — {m}"),
    cli_install_usage: "使い方:gtree install-claude [--dir <パス>] [--no-mcp]",
    cli_uninstall_usage: "使い方:gtree uninstall-claude [--no-mcp]",
    cli_help: "gtree — worktree ネイティブな Git GUI

使い方:
  gtree [--repo <path>] [--tab <ビュー>]     アプリを開く。ビュー:overview graph diff timeline file ai network
  gtree <パス>[:行[:列]] …                  フォルダ / ファイルを gtree で開く(起動中ならそのウィンドウで)。
                                             `gtree .` で今のフォルダ。設定 → 「gtree コマンドをインストール」
  gtree worktrees [--repo <path>]            worktree とブランチの状態を出力(JSON)
  gtree snapshot [--repo <p>] [--label <t>]  (旧)作業ツリーのスナップショットを記録。「AI の各ターン」のチェックポイントに置き換え済み
  gtree claude-sessions [--repo <path>] [--search <q>]  このリポジトリの Claude Code セッション一覧 / 検索(JSON)
  gtree agent-event                          stdin からエージェントのフックイベントを読む(フックから呼ばれる)
  gtree install-claude [--dir <p>] [--no-mcp]  Claude Code 連携をインストール(フック + MCP)。
                                             設定 → Claude Code 連携 からの方が簡単です
  gtree uninstall-claude [--no-mcp]          Claude Code 連携を削除
  gtree install-cli | uninstall-cli          ターミナルの PATH に gtree コマンドを入れる / 外す
  gtree deps [--json]                        プロジェクト間の依存(自動検出 + 手動宣言)
  gtree deps add|rm <プロジェクト> <依存先> [メモ]  依存を宣言 / 削除
  gtree mcp                                  エージェント向け MCP サーバー(他のエージェントを見る / 聞く)
  gtree session-context                      SessionStart フック用:他のエージェントの近況を注入
  gtree --help                               このヘルプを表示\n",
    open_bad_flag: |f| format!("gtree: 不明なオプション {f}(gtree --help を参照)"),
    open_missing: |p| format!("gtree: ファイルまたはフォルダがありません: {p}"),
    open_failed: "gtree: gtree を起動できませんでした",
    open_timeout: "gtree: gtree が応答しません。古い gtree が起動中なら終了してからもう一度お試しください。",
    problem_new_hooks: "gtree の新しいチェックがまだ入っていません(AI がファイルを編集する前に、同じワークツリーの別セッションが直前に変更していないか確認します)。",
    hook_edit_guard: "編集しようとしているファイルを同じワークツリーの別セッションが直前に変更していたら、先に読み直すよう知らせます(知らせるだけで止めません)。",
    off_edit_guard: "オフにすると:同じワークツリーで 2 つのセッションが同じファイルを編集したとき、知らないうちに上書きし合います。",
    codex_title: "Codex",
    codex_desc: "Codex もつなぐと、そのセッションも同じように見えます。何をしているか、いつあなたを待っているか。\
                 同じファイルを触る前にエージェント同士で知らせ合います。",
    codex_connect: "Codex をつなぐ",
    codex_disconnect: "切断",
    codex_repair: "つなぎ直す",
    codex_on: "接続済み",
    codex_off: "未接続",
    codex_needs_update: "つなぎ直しが必要",
    codex_bad_file: |p| format!("{p} を読めないため、何も変更していません。ファイルを直してからもう一度お試しください。"),
    codex_trust_note: "~/.codex/hooks.json に gtree の項目を追加し、信頼済みにします(/hooks での承認は不要)。\
                       開いている Codex のセッションは再起動すると反映されます。",
    codex_installed: "Codex をつなぎました。開いている Codex のセッションを再起動すると反映されます。",
    codex_uninstalled: "Codex を切断しました。",
    codex_failed: |e| format!("Codex をつなげませんでした:{e}"),
    codex_mcp_manual: |c| format!("Codex が見つからないため、gtree のツールは追加していません。Codex を入れたら次を実行してください:{c}"),
    agent_desc: |name| format!("{name} もつなぐと、セッションの状態・通知・ファイル競合の事前警告がそのまま使えます。"),
    agent_connect: |name| format!("{name} をつなぐ"),
    agent_not_installed: "未インストール",
    agent_install_cli: "インストール",
    agent_docs: "ドキュメント",
    agent_installed: |name| format!("{name} をつなぎました。開いている {name} セッションは再起動すると反映されます。"),
    agent_uninstalled: |name| format!("{name} を切断しました。"),
    agent_failed: |name, e| format!("{name} を更新できませんでした:{e}"),
    agent_mcp_manual: |name, c| format!("{name} が見つからないため、gtree のツールは追加していません。インストール後に実行してください:{c}"),
};

pub const ZH: Claude = Claude {
    status_installed: "已连上",
    status_not_installed: "未连上",
    status_needs_update: "需要修复",
    why: "连上后,gtree 能看到每个会话在干活、在等你还是已经空闲,每一轮自动存档、改坏了能退回。只会在 Claude Code 的设置里加几条 gtree 自己的记录,随时能断开。",
    details_scripts: |d| format!("在 {d} 写三个小脚本(agent-hook.sh、session-context.sh、edit-guard.sh)。"),
    details_settings: |p| {
        format!(
            "在 {p} 里增加 gtree 自己的 hook 条目。改之前先备份(settings.json.gtree.bak),\
             只动 gtree 的条目,你自己和别的工具的条目原样保留。"
        )
    },
    details_mcp: "用 claude 命令注册一个名为 gtree 的 MCP 服务(用户级)。",
    details_backup: |p| format!("最近一次备份:{p}"),
    details_exe: |x| format!("脚本调用的 gtree:{x}"),
    details_legacy: "~/.claude/CLAUDE.md 里还留着旧版的 gtree-snapshot 段,安装时会删掉(只删那一段)。",
    hook_not_active: "未生效 —— 点「更新」",
    btn_install: "连上 Claude Code",
    btn_update: "修复",
    btn_uninstall: "断开",
    uninstall_confirm: "断开后,gtree 看不到 Claude Code 的状态,也不再记录每一轮。gtree 本身和你的数据都保留。",
    btn_confirm_uninstall: "断开",
    location: "安装位置",
    location_desc: "hook 脚本放在哪。改了会把脚本挪过去,并同步改 settings.json。",
    location_default: "默认",
    btn_change_location: "更改…",
    btn_reveal: "在 Finder 中显示",
    choose_location: "选择",
    hooks_title: "Hook",
    hooks_desc: "关掉一条 = 从 settings.json 移除它;重新安装时保持关闭。",
    matcher_all: "全部",
    hook_session_start: "会话开始时上报,侧栏显示它。",
    hook_session_context: "新会话开始时告诉它别处有谁在干活。",
    hook_prompt: "你发提问时上报,显示「在干活」,并留下这轮的提问给「AI 每一轮」。",
    hook_pre_tool: "它要改文件 / 跑命令时上报,用来显示在改什么。",
    hook_notification: "等你授权时推送通知。",
    hook_stop: "一轮结束时上报,回到空闲,并把这一轮和检查点记进「AI 每一轮」。",
    hook_session_end: "会话结束时上报,清掉它的卡片。",
    off_session_start: "关掉后:会话要等第一次提问才出现。",
    off_session_context: "关掉后:新会话不知道别的 agent 在干什么。",
    off_prompt: "关掉后:侧栏不显示「在干活」,「AI 每一轮」也记不下提问。",
    off_pre_tool: "关掉后:卡片看不到它在改哪个文件、跑什么命令。",
    off_notification: "关掉后:Claude 等你授权时不推通知,卡片也不显示「等待你」。",
    off_stop: "关掉后:「AI 每一轮」不再记录,一轮结束后侧栏也一直显示在忙。",
    off_session_end: "关掉后:关掉的会话卡片要等过期才消失。",
    mcp: "MCP 服务",
    mcp_desc: "让 agent 之间互相看、互相问(who_is_working、ask 等)。",
    mcp_checking: "检查中…",
    mcp_registered: "已注册",
    mcp_not_registered: "未注册",
    mcp_other_exe: "注册的是另一个 gtree",
    mcp_no_claude: "找不到 claude 命令",

    problem_exe_changed: |x| format!("脚本指向的是另一个 gtree({x})。"),
    problem_script_missing: "hook 脚本不见了。",
    problem_script_outdated: "hook 脚本是别的版本生成的。",
    problem_entry_unexpected: "你关掉的 hook 还留在 settings.json 里。",
    problem_stale_location: "settings.json 里还有旧安装位置的条目。",
    problem_bad_settings: |e| format!("settings.json 读不了({e})。"),

    toast_installed: "已连上 Claude Code",
    toast_uninstalled: "已断开 Claude Code",
    toast_moved: "安装位置已更改",
    toast_failed: "Claude Code 连接:操作没有完成",
    toast_restart: "正在跑的 Claude Code 会话重开一次就能被看到。",

    hint_not_installed: "还没连上 Claude Code —— 连上后才能看到每个会话在干活、在等你还是已经空闲,每一轮也会自动存档。",
    hint_needs_update: "Claude Code 连接需要修复 —— 会话状态可能已经不再刷新。",
    hint_open_settings: "设置",

    step_scripts: |d| format!("hook 脚本 → {d}"),
    step_settings: |p, n, r, b| {
        let mut s = format!("{p}:gtree 的 hook 条目 {n} 条");
        if r > 0 {
            s.push_str(&format!("(清掉旧的 {r} 条)"));
        }
        if !b.is_empty() {
            s.push_str(&format!(",备份:{b}"));
        }
        s
    },
    step_removed_scripts: |d| format!("已删除 {d} 里 gtree 的脚本"),
    step_legacy_prompt: |p| format!("已删除 {p} 里旧版的 gtree-snapshot 段"),
    step_mcp_registered: "MCP 服务已注册(用户级,名字 gtree)",
    step_mcp_removed: "MCP 服务已移除",
    step_mcp_no_claude: |c| format!("没找到 claude 命令,请手动运行:{c}"),
    step_mcp_failed: |e| format!("MCP 服务注册失败:{e}"),

    fail_no_home: "找不到 HOME 环境变量。",
    fail_unsafe_path: |p| format!("不支持的路径(须为绝对路径,且不含 \" $ ` \\):{p}"),
    fail_create_dir: |p, e| format!("创建 {p} 失败:{e}"),
    fail_write_script: |p, e| format!("写 {p} 失败:{e}"),
    fail_bad_settings: |p, e| format!("{p} 不是合法的 JSON({e})。gtree 不会覆盖它,请先修好。"),
    fail_write_settings: |p, e| format!("写 {p} 失败:{e}"),
    fail_write_claude_md: |p, e| format!("写 {p} 失败:{e}"),

    cli_installed: |d| format!("gtree:Claude Code 集成已安装({d})"),
    cli_uninstalled: "gtree:Claude Code 集成已卸载",
    cli_restart: "重启 Claude Code 会话后,侧栏会实时显示各 worktree 的 agent 状态;需要授权时推系统通知。",
    cli_failed: |m| format!("gtree:失败 —— {m}"),
    cli_install_usage: "用法:gtree install-claude [--dir <路径>] [--no-mcp]",
    cli_uninstall_usage: "用法:gtree uninstall-claude [--no-mcp]",
    cli_help: "gtree —— worktree 原生的 Git 图形工具

用法:
  gtree [--repo <path>] [--tab <视图>]       打开界面;视图:overview graph diff timeline file ai network
  gtree <路径>[:行[:列]] …                  在 gtree 里打开文件夹 / 文件(已经开着就交给那个窗口);
                                             `gtree .` 打开当前文件夹。设置 → 安装 gtree 命令
  gtree worktrees [--repo <path>]            输出 worktree 与分支状态(JSON)
  gtree snapshot [--repo <p>] [--label <t>]  (旧版)记录一轮工作区快照,已由「AI 每一轮」的检查点取代
  gtree claude-sessions [--repo <path>] [--search <q>]  本仓库的 Claude Code 历史会话 / 搜索对话(JSON)
  gtree agent-event                          从 stdin 读 agent hook 事件(供 hook 调用)
  gtree install-claude [--dir <p>] [--no-mcp]  安装 Claude Code 集成(hook + MCP);
                                             更方便的是在 设置 → Claude Code 集成 里装
  gtree uninstall-claude [--no-mcp]          卸载 Claude Code 集成
  gtree install-cli | uninstall-cli          把 gtree 命令放进终端的 PATH / 拿掉
  gtree deps [--json]                        项目之间的依赖(自动识别 + 手动声明)
  gtree deps add|rm <项目> <被依赖项目> [说明]  手动声明 / 删除依赖
  gtree mcp                                  给 agent 的 MCP 服务(看 / 问别的 agent)
  gtree session-context                      SessionStart hook 用:注入其他 agent 的近况
  gtree --help                               显示本帮助\n",
    open_bad_flag: |f| format!("gtree: 不认识的选项 {f}(见 gtree --help)"),
    open_missing: |p| format!("gtree: 没有这个文件或文件夹:{p}"),
    open_failed: "gtree: 没能启动 gtree",
    open_timeout: "gtree: gtree 没有响应。如果开着的是旧版 gtree,退出后再试一次。",
    problem_new_hooks: "gtree 新增了一项提醒还没装上(AI 改文件前,看看同一工作区里别的会话是不是刚改过它)。",
    hook_edit_guard: "它要改的文件刚被同一工作区里的另一个会话改过时,提醒它先重新读一遍(只提醒,不拦)。",
    off_edit_guard: "关掉后:同一工作区开两个会话时,改同一个文件会悄悄互相覆盖,没人提醒。",
    codex_title: "Codex",
    codex_desc: "把 Codex 也连上,它的会话一样看得见:在干什么、什么时候在等你;改同一个文件前,AI 之间会互相打招呼。",
    codex_connect: "连上 Codex",
    codex_disconnect: "断开",
    codex_repair: "重新连接",
    codex_on: "已连上",
    codex_off: "未连上",
    codex_needs_update: "需要重新连接",
    codex_bad_file: |p| format!("{p} 读不了,什么都没改。修好这个文件后再试一次。"),
    codex_trust_note: "会在 ~/.codex/hooks.json 里加上 gtree 自己的几条记录,并标记为已信任,不用你再去 /hooks 里批准。\
                       开着的 Codex 会话重开后生效。",
    codex_installed: "Codex 已连上。开着的 Codex 会话重开后生效。",
    codex_uninstalled: "Codex 已断开。",
    codex_failed: |e| format!("没能连上 Codex:{e}"),
    codex_mcp_manual: |c| format!("没找到 Codex,gtree 的工具还没加进去。装好 Codex 后运行:{c}"),
    agent_desc: |name| format!("连上 {name} 后,它的会话状态、通知、检查点与改文件撞车提醒都能一起生效。"),
    agent_connect: |name| format!("连上 {name}"),
    agent_not_installed: "本机未安装",
    agent_install_cli: "下载安装",
    agent_docs: "安装说明",
    agent_installed: |name| format!("{name} 已连上。开着的 {name} 会话重开后生效。"),
    agent_uninstalled: |name| format!("{name} 已断开。"),
    agent_failed: |name, e| format!("{name} 操作失败:{e}"),
    agent_mcp_manual: |name, c| format!("没找到 {name},gtree 的工具还没加进去。装好后运行:{c}"),
};
