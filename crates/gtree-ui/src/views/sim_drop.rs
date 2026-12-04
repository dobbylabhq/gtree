//! 右面板「模拟器」:把 .app 从 Finder 拖到画面上 = 装进这台设备并打开。
//!
//! 画面那块上面叠一层平时完全透明的接收层:外部文件拖到它上面时(`drag_over::<ExternalPaths>`)显出来 ——
//! 半透明底、主色虚线框、「松开即可装进这台模拟器」。它不拦鼠标(普通命中区域),平时点画面照常是触摸。
//! 松开后后台检查 → 安装 → 启动([`install_dropped`],和 MCP 的 `sim_install` / `sim_build` 同一套检查:
//! 真机版、.ipa 给明确的原因),画面底部一条状态告诉结果。

use super::root::RootView;
use crate::i18n::t;
use gpui::*;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 装好的提示留多久。
const DONE_SHOWN: Duration = Duration::from_secs(4);

/// 拖进来的 App 装到哪一步了(画面底部的状态条)。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DropInstall {
    Installing { udid: String, name: String },
    Done { udid: String, name: String },
    Failed { udid: String, text: String },
}

impl DropInstall {
    fn udid(&self) -> &str {
        match self {
            Self::Installing { udid, .. } | Self::Done { udid, .. } | Self::Failed { udid, .. } => udid,
        }
    }
}

/// 拖进来的几个文件里挑要装的那个:第一个 .app / .ipa(.ipa 也挑出来,好告诉用户为什么装不了)。
pub(crate) fn drop_target(paths: &[PathBuf]) -> Option<PathBuf> {
    let is_pkg = |p: &&PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app") || e.eq_ignore_ascii_case("ipa"));
    paths.iter().find(is_pkg).cloned()
}

/// 装失败的原因:认得出的(真机版、.ipa…)用界面语言说清楚,其余原样。
pub(crate) fn drop_error_text(e: &anyhow::Error) -> String {
    use gtree_sim::build::NotInstallable;
    let s = &t().sim;
    match e.downcast_ref::<NotInstallable>() {
        Some(NotInstallable::Ipa) => s.drop_ipa.into(),
        Some(NotInstallable::DeviceBuild) => s.drop_device_build.into(),
        Some(NotInstallable::OtherPlatform(p)) => (s.drop_other_platform)(p),
        Some(NotInstallable::NotAnApp) => s.drop_not_app.into(),
        None => (s.install_failed)(&super::common::one_line(&format!("{e:#}"))),
    }
}

/// 拿到路径之后的事(会阻塞,放后台):检查 → 装 → 启动。成功返回 App 名,失败返回给用户看的话。
pub(crate) fn install_dropped(udid: &str, path: &Path) -> Result<String, String> {
    gtree_sim::build::install_and_launch(udid, path).map(|app| app.name).map_err(|e| {
        tracing::warn!("simulator: drop install {}: {e:#}", path.display());
        drop_error_text(&e)
    })
}

impl RootView {
    /// 给模拟器画面那块挂上拖放安装:拖到上面时显出提示,底部一条安装状态。
    pub(crate) fn sim_drop_zone(&self, body: Div, udid: &str, cx: &mut Context<Self>) -> Div {
        let s = &t().sim;
        let theme = cx.theme();
        let (fg, muted, bg, primary) = (theme.foreground, theme.muted_foreground, theme.background, theme.primary);
        let id = udid.to_string();
        // 平时透明(opacity 0)、不挡点按;文件拖到上面才显出来
        let overlay = v_flex()
            .id("sim-drop")
            .absolute()
            .top_1()
            .left_1()
            .right_1()
            .bottom_1()
            .items_center()
            .justify_center()
            .gap_1()
            .px_6()
            .rounded_lg()
            .border_2()
            .border_dashed()
            .border_color(primary)
            .bg(bg.opacity(0.9))
            .opacity(0.)
            .drag_over::<ExternalPaths>(|st, _, _, _| st.opacity(1.))
            .on_drop(cx.listener(move |this, p: &ExternalPaths, _w, cx| this.sim_dropped(id.clone(), p.paths().to_vec(), cx)))
            .child(super::common::licon("arrow-down-to-line").size_6().text_color(primary))
            .child(div().text_sm().text_color(fg).text_center().child(s.drop_hint))
            .child(div().text_xs().text_color(muted).text_center().child(s.drop_hint_sub));
        let status = self.sim.drop.clone().filter(|d| d.udid() == udid).map(|d| {
            let bar = h_flex().absolute().bottom_3().left_3().right_3().min_h(px(26.)).px_2().py_1().gap_1p5().items_center().rounded_md().text_xs();
            match d {
                DropInstall::Installing { name, .. } => bar
                    .bg(theme.secondary)
                    .text_color(muted)
                    .child(super::common::licon("package").size_3p5().flex_none())
                    .child(div().min_w_0().truncate().child((s.installing)(&name)))
                    .into_any_element(),
                DropInstall::Done { name, .. } => bar
                    .bg(theme.secondary)
                    .text_color(fg)
                    .child(super::common::licon("circle-check").size_3p5().flex_none().text_color(muted))
                    .child(div().min_w_0().truncate().child((s.installed)(&name)))
                    .into_any_element(),
                // 装不了:红色(要用户换个包),整段原因都显示(会折行),点一下收起
                DropInstall::Failed { text, .. } => {
                    let red = super::tokens::danger();
                    bar.id("sim-drop-failed")
                        .items_start()
                        // 叠在手机画面上:浅红要先垫一层不透明的底,不然底下的画面透上来
                        .bg(theme.background.blend(super::tokens::tint(red)))
                        .text_color(red)
                        .cursor_pointer()
                        .child(div().flex_1().min_w_0().child(text))
                        .child(super::common::licon("x").size_3p5().flex_none().mt(px(1.)))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.sim.drop = None;
                            cx.notify();
                        }))
                        .into_any_element()
                }
            }
        });
        body.children(status).child(overlay)
    }

    /// 松开了:挑出 .app / .ipa,后台检查、安装、启动,结果写进状态条。
    pub(crate) fn sim_dropped(&mut self, udid: String, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if matches!(self.sim.drop, Some(DropInstall::Installing { .. })) {
            return;
        }
        let Some(path) = drop_target(&paths) else {
            self.sim.drop = Some(DropInstall::Failed { udid, text: t().sim.drop_not_app.into() });
            cx.notify();
            return;
        };
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        tracing::info!(path = %path.display(), "simulator: installing a dropped app");
        self.sim.drop = Some(DropInstall::Installing { udid: udid.clone(), name });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let u = udid.clone();
            let res = cx.background_executor().spawn(async move { install_dropped(&u, &path) }).await;
            let done = match res {
                Ok(name) => DropInstall::Done { udid, name },
                Err(text) => DropInstall::Failed { udid, text },
            };
            let auto_hide = matches!(done, DropInstall::Done { .. });
            let _ = this.update(cx, |v, cx| {
                v.sim.drop = Some(done.clone());
                cx.notify();
            });
            if auto_hide {
                cx.background_executor().timer(DONE_SHOWN).await;
                let _ = this.update(cx, |v, cx| {
                    if v.sim.drop.as_ref() == Some(&done) {
                        v.sim.drop = None;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{drop_target, install_dropped};
    use std::path::PathBuf;

    #[test]
    fn 挑第一个_app_或_ipa() {
        let p = |v: &[&str]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(drop_target(&p(&["/a/readme.md", "/a/Demo.app", "/a/B.app"])), Some("/a/Demo.app".into()));
        assert_eq!(drop_target(&p(&["/a/x.IPA"])), Some("/a/x.IPA".into()));
        assert_eq!(drop_target(&p(&["/a/readme.md"])), None);
    }

    #[test]
    fn 真机版和ipa装之前就拦下_说清楚原因() {
        let s = &crate::i18n::t().sim;
        let d = std::env::temp_dir().join(format!("gtree-ui-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // 真机版:Info.plist 只写了 iPhoneOS(不用真设备,检查在安装之前)
        std::fs::create_dir_all(d.join("Dev.app")).unwrap();
        std::fs::write(
            d.join("Dev.app/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.example.dev</string>
<key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
</dict></plist>"#,
        )
        .unwrap();
        std::fs::write(d.join("x.ipa"), b"PK").unwrap();
        std::fs::write(d.join("notes.txt"), b"").unwrap();
        assert_eq!(install_dropped("NO-DEVICE", &d.join("Dev.app")), Err(s.drop_device_build.to_string()));
        assert_eq!(install_dropped("NO-DEVICE", &d.join("x.ipa")), Err(s.drop_ipa.to_string()));
        assert_eq!(install_dropped("NO-DEVICE", &d.join("notes.txt")), Err(s.drop_not_app.to_string()));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
