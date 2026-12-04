//! MCP(和以后的插件)→ gtree 界面的双向通道:请 gtree 开标签、往标签里打字、列标签、弹卡片让用户批准。
//!
//! 走界面已经在听的单实例 socket(`~/.gtree/gui.sock`,见 gtree-ui 的 `open_request.rs`):v1 是「打开文件」,
//! 这里加 v2 —— 客户端写一行 `{"v":2,"rpc":<Cmd>}`,界面执行完回一行 [`Reply`]。
//!
//! 要用户点头的(开标签、往别人的标签里打字、批准卡片)不能占着 socket 等:界面先回 `Pending{id}`,
//! 用户点了以后把结果写进 `~/.gtree/rpc/<id>.json`,调用方轮询它([`wait_pending`])。id 随机,`Pending` 另带一个随机
//! `nonce`,结果文件里的对得上才算 —— 别的进程往 `rpc/` 里抢先放一份「批准了」骗不过调用方。
//! 调用方不等了(用户在 Claude Code 里按了 Esc)发 `Withdraw{id}`,卡片收回。
//!
//! **批准由界面强制**:开标签、打字这两条命令界面一律先弹卡片,不看调用方怎么说 —— 插件写错了、
//! agent 被提示注入了,都绕不过去。socket 本身 0600、`~/.gtree` 0700,只有本用户能连;一行请求最长 [`MAX_LINE`];
//! 要批准的命令和读屏按 socket 对端进程认来源(沿父进程链找 claude / codex,认不出的读屏直接拒)。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// 发起方:卡片上要写清楚「谁要这么做」。
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Origin {
    /// 发起的会话 id(可能为空:认不出来时)
    #[serde(default)]
    pub session: String,
    /// 「项目 / worktree」
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub cwd: PathBuf,
    /// 发起请求、在等结果的进程。它没了(调用方取消、插件脚本被杀)卡片就不再显示
    #[serde(default)]
    pub pid: u32,
    /// 发起方自己是第几层委派出来的(用户亲手开的是 0)。见 [`DEPTH_ENV`]
    #[serde(default)]
    pub depth: u32,
}

/// 委派出去的 agent 启动时带的环境变量:它是第几层(1 = 用户的 agent 委派的)。它起的 `gtree mcp` 继承这个变量,
/// 再委派时界面据此拦下超过 [`MAX_DEPTH`] 的 —— agent 改不了自己 MCP 进程的环境。
pub const DEPTH_ENV: &str = "GTREE_DELEGATE_DEPTH";

/// 最多几层:用户的 agent → 委派 → 再委派为止。
pub const MAX_DEPTH: u32 = 2;

/// 同时在跑的委派 agent 最多几个(每个都在花钱、改代码)。
pub const MAX_ACTIVE: usize = 4;

/// 这个进程是第几层(读 [`DEPTH_ENV`])。
pub fn own_depth() -> u32 {
    std::env::var(DEPTH_ENV).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Cmd {
    /// 列出界面里开着的终端标签和状态。立即回。
    ListTabs,
    /// 在 `worktree` 新开一个 agent 标签,首条消息是 `prompt`。要批准;批准后回 `{"tab": 标记, "worktree": 路径}`。
    /// `task` 非 0:发起方会话属于这个任务,新标签带 `GTREE_TASK=<task>` + `GTREE_TASK_ROLE=assist`(帮手的每一轮挂到同一任务下)。
    /// 0 时不序列化 —— 和老版本的请求一模一样;老版本界面收到带 `task` 的也只是忽略(不开 deny_unknown_fields)。
    OpenTab {
        worktree: PathBuf,
        agent: String,
        prompt: String,
        from: Origin,
        #[serde(default, skip_serializing_if = "is_zero")]
        task: i64,
    },
    /// 往标签 `tab` 里的 agent 发一段话(粘贴 + 回车)。要批准;只在它空闲、输入框是空的时候打。
    SendInput { tab: String, text: String, from: Origin },
    /// 读标签当前屏幕上的字(最后 `lines` 行)。立即回 `{"text": ..}`。看对方卡在什么提示上用。
    ReadScreen { tab: String, lines: usize },
    /// 叫停某个标签里的 agent(按一下 Esc,打断它这一轮)。自己委派开出来的标签直接做,别的要批准。
    Interrupt { tab: String, from: Origin },
    /// 纯批准卡片。回 `{"approved": bool}`。
    Approve { title: String, detail: String, from: Origin },
    /// 调用方不等了:收回卡片。
    Withdraw { id: String },
    /// 换个 agent 接着做(交接 · 接手):在**同一个** worktree 开新标签跑 `agent`,首句是交接包 `prompt`,
    /// 环境带 `GTREE_TASK=<task>`。要用户点头(决策卡「换谁接着做?」,用户可以在卡上换成别的 agent);
    /// 批准后回 `{"tab": 标记, "agent": 实际接手的 agent}`。老版本界面不认这条命令 → 回「不支持」。
    Handoff { worktree: PathBuf, agent: String, task: i64, prompt: String, card: HandoffCard, from: Origin },
}

/// 决策卡上「手上的事」和来由(调用方收集好交过来,界面主线程不读盘)。
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct HandoffCard {
    /// 目标原话
    #[serde(default)]
    pub goal: String,
    /// TODO 还剩几步(读不到为 None)
    #[serde(default)]
    pub todo_left: Option<usize>,
    /// 没提交的文件数
    #[serde(default)]
    pub dirty: usize,
    /// 停在哪
    #[serde(default)]
    pub stopped_at: String,
    /// 原来是谁在做(agent id)
    #[serde(default)]
    pub from_agent: String,
    /// 原来那个会话(界面据此找它的标签)
    #[serde(default)]
    pub from_session: String,
    /// 来由:`interrupted`(被迫停下)/ `requested`(它主动交出)/ `user`(用户点 / 敲命令)
    #[serde(default)]
    pub reason: String,
    /// 被迫停下的原因(P1 认出的)
    #[serde(default)]
    pub interruption: Option<gtree_core::Interruption>,
    /// 原 agent 还在干活:主按钮写「停下 X,交给 Y」,批准时先按 Esc 停下它
    #[serde(default)]
    pub owner_busy: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Reply {
    Done { data: Value },
    /// 等用户点;结果之后写进 [`result_path`]。`nonce` 是界面给这一次随机生成的,结果文件里带同一个才算数
    /// (别的进程抢先往 `rpc/` 里放一份「批准了」骗不过调用方)。老版本界面不带,为空时不核对
    Pending {
        id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        nonce: String,
    },
    /// 做不了 / 用户拒绝了。`error` 是给 agent 看的一句话;`code` 给程序认(`declined` = 用户拒绝),
    /// 别靠 `error` 的措辞判断 —— 界面和 MCP 两个进程的语言不一定一样
    Failed {
        error: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        code: String,
    },
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize)]
struct Wire {
    v: u32,
    rpc: Cmd,
}

pub fn encode(cmd: &Cmd) -> String {
    serde_json::to_string(&Wire { v: 2, rpc: cmd.clone() }).unwrap_or_default()
}

/// 界面这边:一行是不是 v2 请求。
/// 一行请求最长多少字节(界面那头读到这么多还没换行就不读了)。最长的合法请求是交给别的 agent 的话
/// (2 万字,JSON 转义后最坏也到不了这么多)。
pub const MAX_LINE: usize = 512 * 1024;

pub fn decode(line: &str) -> Option<Cmd> {
    let w: Wire = serde_json::from_str(line.trim()).ok()?;
    (w.v == 2).then_some(w.rpc)
}

// ── socket 路径(界面和客户端共用) ──────────────────────────────────────

/// Unix socket 路径的上限:`sockaddr_un.sun_path` 在 macOS 上是 104 字节,含结尾的 NUL,所以路径本身最多 103。
pub const SOCK_PATH_MAX: usize = 103;

/// 路径太长时退到的目录的上一级。用固定的 `/tmp` 而不是 `$TMPDIR`:从 Finder 起的界面和终端里的 `gtree`
/// 拿到的环境不一定一样,两头必须算出同一个路径。
pub const SHORT_SOCK_BASE: &str = "/tmp";

/// 内嵌终端里告诉 `gtree` 命令(和里面 claude 起的 `gtree mcp`)「找我这个实例」的环境变量。
pub const SOCK_ENV: &str = "GTREE_SOCK";

pub fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid 不会失败、没有副作用
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// 平常是 `<home>/.gtree/gui.sock`(Dev 版 `gui-dev.sock`);这个路径超过 [`SOCK_PATH_MAX`] 时
/// (HOME 很深,bind 会失败)改用 `<base>/gtree-<uid>/<home 的短哈希>-gui.sock`。目录按用户分、权限 0700,
/// 哈希区分同一用户的不同 HOME(测试时的临时 HOME 不会和正开着的界面撞)。
pub fn socket_for(home: &Path, release: bool, uid: u32, base: &Path) -> PathBuf {
    let name = if release { "gui" } else { "gui-dev" };
    let normal = home.join(".gtree").join(format!("{name}.sock"));
    if normal.as_os_str().len() <= SOCK_PATH_MAX {
        return normal;
    }
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(home.as_os_str().as_encoded_bytes());
    let hash: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    base.join(format!("gtree-{uid}")).join(format!("{hash}-{name}.sock"))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// 去哪找界面:先看 `GTREE_SOCK`(在 gtree 内嵌终端里起的 claude 带着它,就找开它的那个实例),
/// 再试正式版、Dev 版。
fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(s) = std::env::var_os(SOCK_ENV).filter(|s| !s.is_empty()) {
        v.push(PathBuf::from(s));
    }
    if let Some(h) = home() {
        for release in [true, false] {
            let p = socket_for(&h, release, current_uid(), Path::new(SHORT_SOCK_BASE));
            if !v.contains(&p) {
                v.push(p);
            }
        }
    }
    v
}

fn not_running() -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        crate::tr(
            "gtree 界面没开着(或者是调试实例、没在听)。请用户先打开 gtree。",
            "The gtree app isn't running (or it's a debug instance that isn't listening). Ask the user to open gtree first."
        )
    )
}

/// 发一条命令,等界面回一行。
#[cfg(unix)]
pub fn call(cmd: &Cmd) -> anyhow::Result<Reply> {
    use std::os::unix::net::UnixStream;
    let mut stream = None;
    for p in candidates() {
        if let Ok(s) = UnixStream::connect(&p) {
            stream = Some(s);
            break;
        }
    }
    let s = stream.ok_or_else(not_running)?;
    s.set_read_timeout(Some(Duration::from_secs(15)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut w = &s;
    w.write_all(encode(cmd).as_bytes())?;
    w.write_all(b"\n")?;
    let mut line = String::new();
    BufReader::new(&s).read_line(&mut line)?;
    serde_json::from_str::<Reply>(line.trim()).map_err(|_| {
        // 老版本的界面只懂 v1:回的是 `bad request`
        anyhow::anyhow!(
            "{}",
            crate::tr("这个版本的 gtree 界面还不支持这个操作,请更新 gtree。", "This version of the gtree app doesn't support that yet; please update gtree.")
        )
    })
}

#[cfg(not(unix))]
pub fn call(_cmd: &Cmd) -> anyhow::Result<Reply> {
    Err(not_running())
}

// ── 等用户点的结果 ──────────────────────────────────────────────────────

pub fn rpc_dir() -> Option<PathBuf> {
    Some(home()?.join(".gtree").join("rpc"))
}

/// `~/.gtree` 只许自己进(0700):里面有 socket、批准结果、远程访问的密钥、账本。没有就建,已有的(老版本建成 0755)
/// 也改过来。失败只记日志 —— 调它的地方(界面启动、建 socket)不能因此起不来。
pub fn ensure_gtree_home() {
    let Some(h) = home() else { return };
    let d = h.join(".gtree");
    if let Err(e) = ensure_private_dir(&d) {
        tracing::warn!(dir = %d.display(), error = %e, "~/.gtree: chmod 0700 failed");
    }
}

/// 建目录并设成只有自己能进(0700):里面是批准结果、派活记录,别人不该读写。
pub fn ensure_private_dir(d: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(d)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// id 只许字母数字和 `-`,别让它拼出别的路径。
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

pub fn result_path(id: &str) -> Option<PathBuf> {
    valid_id(id).then(|| rpc_dir().map(|d| d.join(format!("{id}.json")))).flatten()
}

/// 界面这边:用户点了,写结果(先写临时文件再改名,读的一方不会读到半截)。结果里带上 [`Reply::Pending`] 给过的 `nonce`。
pub fn write_result(id: &str, nonce: &str, reply: &Reply) -> std::io::Result<()> {
    let p = result_path(id).ok_or_else(|| std::io::Error::other("bad id"))?;
    if let Some(d) = p.parent() {
        ensure_private_dir(d)?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, result_bytes(nonce, reply))?;
    std::fs::rename(tmp, p)
}

/// 结果文件的内容:`Reply` 的 JSON 再加一个 `nonce` 字段(老版本的调用方不认这个字段,照样读得懂)。
fn result_bytes(nonce: &str, reply: &Reply) -> Vec<u8> {
    let mut v = serde_json::to_value(reply).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("nonce".into(), Value::String(nonce.to_string()));
    }
    serde_json::to_vec(&v).unwrap_or_default()
}

/// 读结果文件:nonce 对得上才算(`want` 为空 = 老版本界面没给,不核对)。对不上返回 `Err(())`。
fn read_result(bytes: &[u8], want: &str) -> Option<Result<Reply, ()>> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let got = v.get("nonce").and_then(Value::as_str).unwrap_or("");
    let r: Reply = serde_json::from_value(v.clone()).ok()?;
    if !want.is_empty() && !constant_eq(got.as_bytes(), want.as_bytes()) {
        return Some(Err(()));
    }
    Some(Ok(r))
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// 随机十六进制串(系统随机源)。
pub fn random_hex(bytes: usize) -> String {
    use rand_core::RngCore;
    let mut b = vec![0u8; bytes];
    rand_core::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// 新的待批准 id:随机(猜不到,就没法提前往 `rpc/` 里放它的结果文件)。
pub fn new_id() -> String {
    random_hex(12)
}

/// 和 id 一起发给调用方、写进结果文件的随机数。
pub fn new_nonce() -> String {
    random_hex(16)
}

/// 等用户点。拿到结果就删掉文件。`None` = 超时或调用方取消了(此时已发 `Withdraw` 收回卡片)。
/// `nonce` 是 [`Reply::Pending`] 带来的:结果文件里的对不上就当没写过(删掉、接着等)。
pub fn wait_pending(id: &str, nonce: &str, max: Duration, cancel: &AtomicBool) -> Option<Reply> {
    let path = result_path(id)?;
    let begin = Instant::now();
    let take = |path: &Path| -> Option<Reply> {
        let bytes = std::fs::read(path).ok()?;
        match read_result(&bytes, nonce)? {
            Ok(r) => {
                let _ = std::fs::remove_file(path);
                Some(r)
            }
            Err(()) => {
                tracing::warn!(id, "rpc: result nonce mismatch, ignored");
                let _ = std::fs::remove_file(path);
                None
            }
        }
    };
    loop {
        if let Some(r) = take(&path) {
            return Some(r);
        }
        if cancel.load(Ordering::Relaxed) || begin.elapsed() >= max {
            let _ = call(&Cmd::Withdraw { id: id.to_string() });
            // 撤回和用户点击可能撞在一起:再看一眼
            return take(&path);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// 界面回的失败,带结构化的原因码(`declined` = 用户拒绝)。
#[derive(Debug)]
pub struct RpcError {
    pub error: String,
    pub code: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.error)
    }
}

impl std::error::Error for RpcError {}

/// 失败是不是因为用户拒绝。
pub fn is_declined(e: &anyhow::Error) -> bool {
    e.downcast_ref::<RpcError>().is_some_and(|r| r.code == "declined")
}

/// 发命令;要批准的就等用户点(最多 `max`)。超时 / 取消返回 Err。
pub fn call_and_wait(cmd: &Cmd, max: Duration, cancel: &AtomicBool) -> anyhow::Result<Value> {
    match call(cmd)? {
        Reply::Done { data } => Ok(data),
        Reply::Failed { error, code } => Err(RpcError { error, code }.into()),
        Reply::Pending { id, nonce } => match wait_pending(&id, &nonce, max, cancel) {
            Some(Reply::Done { data }) => Ok(data),
            Some(Reply::Failed { error, code }) => Err(RpcError { error, code }.into()),
            Some(Reply::Pending { .. }) | None if cancel.load(Ordering::Relaxed) => {
                anyhow::bail!("{}", crate::tr("已取消。", "Cancelled."))
            }
            _ => anyhow::bail!(
                "{}",
                crate::tr(
                    "用户一直没有处理这个请求,已经收回。可以先做别的,需要时再发起。",
                    "The user didn't respond, so the request was withdrawn. Do something else and ask again later if needed."
                )
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_roundtrip() {
        let h = Cmd::Handoff {
            worktree: "/r/wt".into(),
            agent: "codex".into(),
            task: 3,
            prompt: "【gtree 转交】…".into(),
            card: HandoffCard { goal: "g".into(), todo_left: Some(2), reason: "interrupted".into(), ..Default::default() },
            from: Origin::default(),
        };
        assert_eq!(decode(&encode(&h)), Some(h));
        let cmd = Cmd::OpenTab {
            worktree: "/r/wt".into(),
            agent: "claude".into(),
            prompt: "修 bug\n第二行".into(),
            from: Origin { session: "abcd1234".into(), place: "gtree / main".into(), cwd: "/r".into(), pid: 1, depth: 0 },
            task: 0,
        };
        let line = encode(&cmd);
        assert!(!line.contains('\n'), "一条命令必须是一行");
        assert!(!line.contains("\"task\""), "不属于任务时和老版本的请求一样");
        assert_eq!(decode(&line), Some(cmd.clone()));
        // 委派挂任务:带上任务 id;老版本发来的(没有 task)按 0 读
        let with_task = Cmd::OpenTab { worktree: "/r/wt".into(), agent: "codex".into(), prompt: "写测试".into(), from: Origin::default(), task: 42 };
        assert_eq!(decode(&encode(&with_task)), Some(with_task.clone()));
        let old = r#"{"v":2,"rpc":{"cmd":"open_tab","worktree":"/r/wt","agent":"codex","prompt":"p","from":{}}}"#;
        assert!(matches!(decode(old), Some(Cmd::OpenTab { task: 0, .. })));
        // v1(打开文件)不是 v2 命令
        assert_eq!(decode(r#"{"v":1,"open":[{"path":"/a"}]}"#), None);
    }

    #[test]
    fn reply_shape() {
        let r: Reply = serde_json::from_str(r#"{"status":"pending","id":"x-1"}"#).unwrap();
        assert_eq!(r, Reply::Pending { id: "x-1".into(), nonce: String::new() });
        let r: Reply = serde_json::from_str(r#"{"status":"pending","id":"x-1","nonce":"ab"}"#).unwrap();
        assert_eq!(r, Reply::Pending { id: "x-1".into(), nonce: "ab".into() });
    }

    #[test]
    fn result_needs_matching_nonce() {
        let ok = Reply::Done { data: serde_json::json!({ "approved": true }) };
        let b = result_bytes("n1", &ok);
        assert_eq!(read_result(&b, "n1"), Some(Ok(ok.clone())));
        // 别人抢先放的(没有 nonce / nonce 不对)不算
        assert_eq!(read_result(&b, "n2"), Some(Err(())));
        let forged = serde_json::to_vec(&ok).unwrap();
        assert_eq!(read_result(&forged, "n1"), Some(Err(())));
        // 老版本界面没给 nonce:不核对
        assert_eq!(read_result(&forged, ""), Some(Ok(ok)));
        assert_eq!(read_result(b"garbage", "n1"), None);
    }

    #[cfg(unix)]
    #[test]
    fn private_dir_fixes_existing_mode() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("gtree-priv-{}", new_id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_dir(&d).unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ids_and_nonces_are_random() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(a.len(), 24);
        assert_eq!(new_nonce().len(), 32);
    }

    #[test]
    fn ids_cannot_escape_dir() {
        assert!(result_path("../../etc/passwd").is_none());
        assert!(result_path("a/b").is_none());
        assert!(result_path("").is_none());
        assert!(valid_id(&new_id()));
    }

    #[test]
    fn long_home_falls_back_to_short_path() {
        let long = PathBuf::from(format!("/Users/{}", "x".repeat(120)));
        let p = socket_for(&long, true, 501, Path::new("/tmp"));
        assert!(p.starts_with("/tmp/gtree-501"));
        assert!(p.as_os_str().len() <= SOCK_PATH_MAX);
        assert_eq!(socket_for(Path::new("/Users/a"), false, 501, Path::new("/tmp")), PathBuf::from("/Users/a/.gtree/gui-dev.sock"));
    }
}
