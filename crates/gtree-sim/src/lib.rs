//! gtree 内置的 iOS 模拟器。
//!
//! - [`simctl`]:建 / 开 / 关设备、装 App、启动 App(包一层 `xcrun simctl`)
//! - [`registry`]:哪些设备归 gtree 管(每个 worktree 可有多台,其中一台是「当前」的),以及「界面该显示哪台」的信号
//! - [`display`]:读设备主屏的画面(IOSurface),给截图和界面的实时画面用
//! - [`hid`]:发触摸、按键、按钮
//! - [`ax`]:读当前界面的无障碍树(元素的角色、文字、id、位置),按文字 / id 找元素
//! - [`build`]:编译 iOS 工程(模拟器版)、装之前认清是不是模拟器版、装进设备并启动
//! - [`models`]:暂时用不了的机型(缺运行时 / 本机 Xcode 不认识 / 运行时不可用)和原因
//! - [`download`]:后台下载 iOS 运行时(`xcodebuild -downloadPlatform iOS`),解析进度、可取消
//! - [`applog`]:App 的 stdout / stderr(启动时重定向到文件)和统一日志(`log show`)
//! - [`crash`]:模拟器里 App 的崩溃报告(宿主机 `~/Library/Logs/DiagnosticReports/*.ips`)
//! - [`appdata`]:只读地看 App 的数据容器(目录树、plist、sqlite)
//!
//! 设备都建在 gtree 自己的设备组里(`~/.gtree/sim/devices`,见 [`simctl::set_dir`]),Simulator.app 和 Xcode 都看不到。
//!
//! 画面和触摸用的是 Xcode 自带的 CoreSimulator / SimulatorKit(私有框架,调用方式参考开源的 idb),
//! 不需要任何 macOS 权限,也不用开 Simulator.app。MCP 进程和界面进程各自直接调,进程之间只靠
//! [`registry`] 的文件传「打开面板、显示哪台」。

pub mod appdata;
pub mod applog;
pub mod build;
pub mod crash;
pub mod download;
pub mod models;
pub mod registry;
pub mod simctl;

#[cfg(target_os = "macos")]
mod objc;

#[cfg(target_os = "macos")]
pub mod display;
#[cfg(target_os = "macos")]
pub mod hid;
#[cfg(target_os = "macos")]
mod ax_read;
pub mod ax;

use std::path::Path;

/// 本机能不能用模拟器:macOS,并且装了 Xcode(CoreSimulator 和开发者目录都在)。
pub fn supported() -> bool {
    cfg!(target_os = "macos")
        && Path::new(CORE_SIMULATOR).exists()
        && developer_dir().is_some_and(|d| Path::new(&d).join(SIMULATOR_KIT_REL).exists())
}

pub(crate) const CORE_SIMULATOR: &str = "/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator";
pub(crate) const SIMULATOR_KIT_REL: &str = "Library/PrivateFrameworks/SimulatorKit.framework/SimulatorKit";

/// Xcode 的开发者目录(`xcode-select -p`);只装了命令行工具、没装 Xcode 时没有 SimulatorKit。
pub fn developer_dir() -> Option<String> {
    static DIR: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(d) = std::env::var("DEVELOPER_DIR") {
            return Some(d);
        }
        let out = std::process::Command::new("xcode-select").arg("-p").output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !s.is_empty()).then_some(s)
    })
    .clone()
}

/// 设备屏幕:像素尺寸和缩放倍数。对外的坐标(点击、截图)一律用「点」= 像素 / scale。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub px_w: u32,
    pub px_h: u32,
    pub scale: f32,
}

impl Screen {
    pub fn pt_w(&self) -> f32 {
        self.px_w as f32 / self.scale
    }
    pub fn pt_h(&self) -> f32 {
        self.px_h as f32 / self.scale
    }
}

/// 一帧画面:BGRA,`w * h * 4` 字节(GPUI 的 `RenderImage` 要的就是 BGRA,不用换通道)。
#[derive(Clone)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
    pub seed: u32,
}

impl Frame {
    /// 存成 PNG(RGBA)。
    pub fn to_png(&self) -> anyhow::Result<Vec<u8>> {
        let mut rgba = self.bgra.clone();
        for p in rgba.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out).write_image(
            &rgba,
            self.w,
            self.h,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(out)
    }
}

use image::ImageEncoder as _;
