//! gtree 的手机远程控制服务(阶段 2:局域网明文 HTTP + WebSocket,接口见 docs/mobile.md 第六节)。
//!
//! 只懂 HTTP / WS 与协议,不懂 GPUI:界面进程实现 [`Host`],把终端和「按键回答」接进来;agent 状态由界面
//! 整份推给 [`Server::set_agents`]。同步线程,不引入 tokio。

pub mod apns;
pub mod devices;
pub mod e2e;
mod files;
mod http;
pub mod ident;
mod images;
mod loopback;
pub mod mdns;
pub mod net;
pub mod notify;
pub mod push;
mod server;
pub mod tailscale;
pub mod convo;
pub mod timeline;
pub mod token;
pub mod tunnel;

pub use server::{Activity, Config, Server};

/// `GET /api/hello` 的内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    /// 电脑名
    pub name: String,
    pub version: String,
    /// 界面语言(`zh` / `en` / `ja`)
    pub lang: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerError {
    /// 不是 gtree 内嵌终端的标签(别处终端里的会话只能看状态)
    NotEmbedded,
    /// 电脑当场重新认了一遍屏幕,和手机带来的指纹对不上(已经换成下一个提示 / 已经处理掉了):没按,手机要刷新
    Changed,
    Failed(String),
}

/// 手机上批准 / 拒绝委派卡片(`POST /api/delegate`)没生效的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DelegateError {
    /// 卡片已经不在了:电脑上处理过、另一台手机抢先了、发起方不等了。什么都没做
    Gone,
    Failed(String),
}

/// 手机上新开任务(`POST /api/task`)没开成的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskError {
    /// 这台电脑不支持(老实现 / 测试)
    Unsupported,
    /// 那条线不在了(目录没了 / 项目没在 gtree 里开着)
    NoWorktree,
    /// 那个 agent 这台电脑上没装 / 不认识
    NoAgent,
    /// 话是空的或太长
    BadPrompt,
    Failed(String),
}

/// 手机看到的那块授权提示的指纹(`/api/agents` 里 `waiting.fp` 原样带回来;算法在 gtree-core 的 `cc_prompt`)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptFp {
    pub question: String,
    pub detail: String,
    pub options: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermError {
    /// 没有这个标签 / 不是内嵌终端
    NotFound,
}

/// 服务端发给手机的终端消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermOut {
    /// 一段 ANSI(整屏或只含变了的行),附带当前行列数(阶段 2 加的可选字段,手机用来对一下自己的尺寸)
    Frame { d: String, cols: u16, rows: u16 },
    Title(String),
    Exit,
}

/// 见 [`Host::file_context`]。
#[derive(Clone, Debug, Default)]
pub struct FileContext {
    pub cwd: Option<std::path::PathBuf>,
    pub roots: Vec<std::path::PathBuf>,
}

/// 一条终端连接。Drop = 手机断开(实现方要放手尺寸、停止推帧)。
pub trait TermConn: Send {
    /// 手机的输入,原样写进 PTY
    fn input(&self, data: String);
    /// 手机在操作:按它的行列改终端尺寸,并补发一整屏
    fn resize(&self, cols: u16, rows: u16);
    /// 手机放手:恢复桌面自己的尺寸
    fn release(&self);
}

/// 界面进程实现。方法在服务线程里被调用,实现方自己负责切到界面线程(阻塞等回复要带超时)。
pub trait Host: Send + Sync + 'static {
    fn hello(&self) -> Hello;
    /// 往标签对应的终端里按一个键;`key` 已校验过,只会是 `"1"`…`"9"` 或 `"esc"`。数字键一定带 `fp`:
    /// 实现方要当场重新认屏幕上的提示,指纹对得上、有这个编号才按,否则回 [`AnswerError::Changed`]
    /// (`esc` 可以不带;带了同样要核对)
    fn answer(&self, tab: &str, key: &str, fp: Option<&PromptFp>) -> Result<(), AnswerError>;
    /// 接上一个终端:`out` 收整屏 / 增量帧 / 标题 / 退出。接上后应立刻(异步)发一整屏
    /// `GET /api/file` 要的上下文:这个标签终端当前所在目录(相对路径按它解析;标签不存在返回 NotFound,
    /// 拿不到目录时 cwd 为 None)和已知 worktree 的根(图片必须落在这些目录、临时目录或 `~/.claude` 之内)
    fn file_context(&self, tab: &str) -> Result<FileContext, TermError>;
    /// 有一台没见过的设备想连(第一次来,电脑上该弹提示)。服务线程里调,实现方要自己切到界面线程;默认什么都不做
    fn device_pending(&self, _p: &devices::PendingDevice) {}
    /// 已知 worktree 的根(`GET /api/image` 用)
    fn roots(&self) -> Vec<std::path::PathBuf>;
    fn term_attach(&self, tab: &str, out: std::sync::mpsc::Sender<TermOut>) -> Result<Box<dyn TermConn>, TermError>;
    /// 接上一个终端的时间线(`WS /api/tl/<tab>`,见 [`timeline`]):`out` 收拼好的消息,接上后应立刻发 `init`。
    /// 默认没有(老的整屏同步仍走 [`Host::term_attach`])
    /// 批准 / 拒绝一张委派卡片(`/api/agents` 的 `delegates[].id`)。实现方要保证同一张卡只生效一次:
    /// 电脑上和手机上同时点,后到的回 [`DelegateError::Gone`]。护栏(层数、并发、受信任规则)由实现方照旧判,
    /// 手机只是另一个按按钮的地方。默认没有委派
    fn decide_delegate(&self, _id: &str, _approve: bool) -> Result<(), DelegateError> {
        Err(DelegateError::Gone)
    }
    /// 手机上新开任务:在 `path`(某个已知 worktree 的根)开一个 `agent` 标签,第一句话是 `prompt`,返回新标签的标记。
    /// 手机就是人在点,不弹二次批准;校验(目录在、agent 装了、项目在 gtree 里开着、话不空不超长)由实现方做。默认不支持
    fn start_task(&self, _path: &std::path::Path, _agent: &str, _prompt: &str) -> Result<String, TaskError> {
        Err(TaskError::Unsupported)
    }
    fn timeline_attach(&self, _tab: &str, _out: std::sync::mpsc::Sender<serde_json::Value>) -> Result<Box<dyn timeline::TlConn>, TermError> {
        Err(TermError::NotFound)
    }
    /// 接上一个标签的对话视图(`WS /api/convo/<tab>`,见 [`convo`]):`cursor` 是手机手上的游标(对得上就只补之后的),
    /// `out` 收拼好的消息,接上后应立刻发 `init` 或 `ev`(找不到会话记录发 `none`)。默认没有
    fn convo_attach(&self, _tab: &str, _cursor: Option<convo::Cursor>, _out: std::sync::mpsc::Sender<serde_json::Value>) -> Result<Box<dyn convo::ConvoConn>, TermError> {
        Err(TermError::NotFound)
    }
}
