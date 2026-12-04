//! 带「不再询问」勾选框的系统确认框。
//!
//! GPUI 的 `window.prompt` 加不了勾选框,所以 macOS 上直接用 `NSAlert` 的 suppression button,
//! 以 sheet 挂在当前窗口上(和 `window.prompt` 外观一致)。sheet 是异步的:不开嵌套的模态循环,
//! 结果从 AppKit 的完成回调经 oneshot 送回 GPUI 的任务。拿不到窗口 / 非 macOS 返回 None,调用方退回 `window.prompt`。

pub struct Answer {
    /// 点的是确认按钮(第一个)
    pub ok: bool,
    /// 勾了「不再询问」
    pub suppress: bool,
}

#[cfg(target_os = "macos")]
pub fn confirm_suppressible(
    title: &str,
    detail: &str,
    ok: &str,
    cancel: &str,
    suppress: &str,
) -> Option<futures_channel::oneshot::Receiver<Answer>> {
    use std::cell::RefCell;

    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSControlStateValueOn, NSModalResponse};
    use objc2_foundation::NSString;

    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    let window = app.keyWindow().or_else(|| app.mainWindow())?;

    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.addButtonWithTitle(&NSString::from_str(ok));
    // 第二个按钮不叫「Cancel」时 esc 不会自动对上它,手动给它 esc
    alert.addButtonWithTitle(&NSString::from_str(cancel)).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.setShowsSuppressionButton(true);
    if let Some(b) = alert.suppressionButton() {
        b.setTitle(&NSString::from_str(suppress));
    }

    let (tx, rx) = futures_channel::oneshot::channel();
    let tx = RefCell::new(Some(tx));
    let held = alert.clone();
    let done = RcBlock::new(move |resp: NSModalResponse| {
        let suppress = held.suppressionButton().is_some_and(|b| b.state() == NSControlStateValueOn);
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(Answer { ok: resp == NSAlertFirstButtonReturn, suppress });
        }
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
    Some(rx)
}

#[cfg(not(target_os = "macos"))]
pub fn confirm_suppressible(
    _title: &str,
    _detail: &str,
    _ok: &str,
    _cancel: &str,
    _suppress: &str,
) -> Option<futures_channel::oneshot::Receiver<Answer>> {
    None
}
