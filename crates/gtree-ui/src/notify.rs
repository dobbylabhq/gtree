//! 系统通知(「AI 在等你」)。
//!
//! - 从 .app 启动的(正式版、打包的 Dev 版):走原生通知中心 `UNUserNotificationCenter` ——
//!   通知挂在 gtree 名下、带 gtree 图标,第一次发之前系统会问一次「允许 gtree 发送通知吗」,点通知跳到那个
//!   worktree。以前走 osascript,通知归在「脚本编辑器」名下,很多人早把它静音了,功能做了却送不到人。
//! - 裸跑的二进制(`cargo run`、`scripts/dev.sh`):原生通知中心要 bundle,直接调会抛异常崩掉,退回 osascript。
//!
//! 谁来发:只有开着的 gtree 界面(看着所有项目的会话状态,能判断「你正看着它」就不发、同一条线不连响)。
//! 界面没开(⌘Q 退了)就不发 —— `gtree agent-event` 是全局 hook,以前它在界面没开时用 osascript 兜底,
//! 用户退出 gtree 后在别处用 Claude Code 仍被打扰。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

/// 通知权限。**要前置问**:引导最后一页「连上并开始」时、设置里「通知」那一行;都没问过的,
/// 第一次真要发时兜底问一次(总比悄悄什么都不发好)。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Permission {
    /// 不是从 .app 启动的(开发时裸跑),发不了原生通知
    Unsupported,
    /// 还没查到
    Unknown,
    NotAsked,
    Allowed,
    Denied,
}

/// 查到的权限(系统回调在别的线程,存这里,界面直接读)
static PERM: AtomicU8 = AtomicU8::new(0);

fn set_perm(p: Permission) {
    PERM.store(
        match p {
            Permission::NotAsked => 1,
            Permission::Allowed => 2,
            Permission::Denied => 3,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

/// 当前的通知权限(缓存值;要最新的先 [`refresh_permission`])。
pub fn permission() -> Permission {
    #[cfg(target_os = "macos")]
    {
        if !native::available() {
            return Permission::Unsupported;
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        return Permission::Unsupported;
    }
    #[allow(unreachable_code)]
    match PERM.load(Ordering::Relaxed) {
        1 => Permission::NotAsked,
        2 => Permission::Allowed,
        3 => Permission::Denied,
        _ => Permission::Unknown,
    }
}

/// 重新查一次权限(异步,结果写进缓存)。
pub fn refresh_permission() {
    #[cfg(target_os = "macos")]
    native::refresh();
}

/// 问用户要通知权限(系统只会弹一次框;已经答过的直接返回结果)。
pub fn request_permission() {
    #[cfg(target_os = "macos")]
    native::request(None);
}

/// 打开系统设置里 gtree 的通知页(用户拒绝过,只能去那里打开)。
pub fn open_system_settings() {
    #[cfg(target_os = "macos")]
    {
        let id = objc2_foundation::NSBundle::mainBundle().bundleIdentifier().map(|s| s.to_string()).unwrap_or_default();
        let url = format!("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={id}");
        let _ = std::process::Command::new("open").arg(url).status();
    }
}

/// 发一条测试通知(设置里「发条测试通知」)。
pub fn test(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        if native::available() {
            native::post(title, body, "test");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (title, body);
}

/// 点了通知、等界面去跳的 worktree。通知中心的回调不在 GPUI 里,先记下,界面的循环来取。
static PENDING_JUMP: Mutex<Option<PathBuf>> = Mutex::new(None);

/// 取走「点了通知要跳去的 worktree」。
pub fn take_pending_jump() -> Option<PathBuf> {
    PENDING_JUMP.lock().ok()?.take()
}

/// 发一条「在等你」。`workdir` 用作通知 id:同一个 worktree 的新通知顶掉旧的,不会堆一串。
pub fn waiting(title: &str, body: &str, workdir: &Path) {
    #[cfg(target_os = "macos")]
    {
        if native::available() {
            native::post(title, body, &format!("{ID_PREFIX}{}", workdir.display()));
            return;
        }
    }
    osascript(title, body);
}

const ID_PREFIX: &str = "wait:";

/// 退路:osascript(通知会归在「脚本编辑器」名下)。
pub fn osascript(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        // 转义双引号,避免 AppleScript 注入 / 语法错误
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"{}\"", esc(body), esc(title));
        let _ = std::process::Command::new("osascript").arg("-e").arg(script).status();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (title, body);
    }
}

/// gtree 现在是不是最前面的 app(你正用着它)。
pub fn app_is_frontmost() -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return false };
        objc2_app_kit::NSApplication::sharedApplication(mtm).isActive()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Dock 图标上的数字 = 侧栏「待处理」的数字(在等你 / 出错了),0 时不挂。值没变就不调系统。
/// 不在 .app 里跑(裸二进制)。
fn raw_binary() -> bool {
    static RAW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RAW.get_or_init(|| !std::env::current_exe().is_ok_and(|e| e.ancestors().any(|a| a.extension().is_some_and(|x| x == "app"))))
}

pub fn set_dock_badge(n: usize) {
    static LAST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
    if LAST.swap(n, Ordering::Relaxed) == n {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        // 直接跑编译出来的二进制(`target/debug/gtree`、dev.sh、测试实例)时 Dock 图标、进程名都和正式版一模一样,
        // 用户会以为开了好几个正式版(用户报过)—— 角标上一直挂着「DEV」区分开。打包好的正式版 / gtree Dev 照旧只显示数字
        let text = match (raw_binary(), n) {
            (true, 0) => Some("DEV".to_string()),
            (true, n) => Some(format!("DEV {n}")),
            (false, 0) => None,
            (false, n) => Some(n.to_string()),
        };
        let label = text.map(|t| objc2_foundation::NSString::from_str(&t));
        objc2_app_kit::NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(label.as_deref());
    }
}

// ───────────────────────── 原生通知中心 ─────────────────────────

#[cfg(target_os = "macos")]
mod native {
    use std::sync::OnceLock;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread};
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNNotificationSettings,
        UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    use super::{set_perm, Permission};

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "GtreeNotificationDelegate"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            /// gtree 在前台时也照样弹(要不要发已经在界面里判断过了:你正看着那个 worktree 就不会发)
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                handler.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::Sound
                    | UNNotificationPresentationOptions::List,));
            }

            /// 点了通知:记下要跳去的 worktree,界面的循环来取
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                handler: &block2::DynBlock<dyn Fn()>,
            ) {
                let id = response.notification().request().identifier().to_string();
                if let Some(wd) = id.strip_prefix(super::ID_PREFIX) {
                    if let Ok(mut p) = super::PENDING_JUMP.lock() {
                        *p = Some(std::path::PathBuf::from(wd));
                    }
                }
                handler.call(());
            }
        }
    );

    struct Center {
        center: Retained<UNUserNotificationCenter>,
        // delegate 是 weak 引用,这里留住它
        _delegate: Retained<Delegate>,
    }
    // 通知中心本身是线程安全的;我们只在主线程调
    unsafe impl Send for Center {}
    unsafe impl Sync for Center {}

    static CENTER: OnceLock<Option<Center>> = OnceLock::new();

    /// 从 .app 启动的才有通知中心(裸跑的二进制没有 bundle id,调了会抛异常)。
    pub fn available() -> bool {
        center().is_some()
    }

    fn center() -> Option<&'static Center> {
        CENTER
            .get_or_init(|| {
                NSBundle::mainBundle().bundleIdentifier()?;
                let center = UNUserNotificationCenter::currentNotificationCenter();
                let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
                center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                // 只查不问:问要前置(引导 / 设置里),别在用户忙别的时候突然弹框
                query(&center);
                Some(Center { center, _delegate: delegate })
            })
            .as_ref()
    }

    fn query(center: &UNUserNotificationCenter) {
        let done = RcBlock::new(|settings: std::ptr::NonNull<UNNotificationSettings>| {
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            set_perm(match status {
                UNAuthorizationStatus::NotDetermined => Permission::NotAsked,
                UNAuthorizationStatus::Denied => Permission::Denied,
                _ => Permission::Allowed,
            });
        });
        center.getNotificationSettingsWithCompletionHandler(&done);
    }

    pub fn refresh() {
        if let Some(c) = center() {
            query(&c.center);
        }
    }

    /// 问权限;`then` 是答完之后要发的那条(兜底问的时候用:答完再发,别先发了被丢掉)。
    pub fn request(then: Option<(String, String, String)>) {
        let Some(c) = center() else { return };
        let done = RcBlock::new(move |granted: Bool, _err: *mut NSError| {
            set_perm(if granted.as_bool() { Permission::Allowed } else { Permission::Denied });
            if let (true, Some((t, b, id))) = (granted.as_bool(), then.as_ref()) {
                add(t, b, id);
            }
        });
        c.center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
    }

    pub fn post(title: &str, body: &str, id: &str) {
        if center().is_none() {
            return;
        }
        // 都没问过(引导里点了「以后再说」、也没去设置里开):兜底问一次,答应了再发
        if super::PERM.load(std::sync::atomic::Ordering::Relaxed) == 1 {
            request(Some((title.to_string(), body.to_string(), id.to_string())));
            return;
        }
        add(title, body, id);
    }

    fn add(title: &str, body: &str, id: &str) {
        let Some(c) = center() else { return };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(id), &content, None);
        c.center.addNotificationRequest_withCompletionHandler(&request, None);
    }
}
