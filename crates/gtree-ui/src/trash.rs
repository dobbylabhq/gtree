//! 把文件 / 文件夹移到废纸篓(文件树的「删除」)。
//!
//! macOS 用 `NSFileManager trashItemAtURL:resultingItemURL:error:` —— 和 Finder 的「移到废纸篓」一样,
//! 能在废纸篓里「放回原处」,不需要任何额外权限(别用 osascript 让 Finder 去删:那要「自动化」授权)。
//! 别的平台、或这个调用失败(网络盘、没有废纸篓的卷)时返回 `Unavailable`,界面再问一次要不要永久删除。

use std::path::Path;

pub enum Trashed {
    Ok,
    /// 移不进废纸篓:原因(界面据此问要不要永久删除)
    Unavailable(String),
}

#[cfg(target_os = "macos")]
pub fn trash(path: &Path) -> Trashed {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let fm = NSFileManager::defaultManager();
    match fm.trashItemAtURL_resultingItemURL_error(&url, None) {
        Ok(()) => Trashed::Ok,
        Err(e) => Trashed::Unavailable(e.localizedDescription().to_string()),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn trash(_path: &Path) -> Trashed {
    Trashed::Unavailable(String::new())
}
