//! 把 `assets/icons/lucide/*.svg` **扫成一张表**内嵌进二进制。
//!
//! 之前这张表是在 `app.rs` 里手写的 `include_bytes!` 白名单 —— 加了 svg 文件却忘了
//! 往白名单里补名字,`AssetSource::load` 就静默回落、图标一声不响地不画出来
//! (排查时完全看不出是资源没找到)。改成编译期扫目录,放文件即可用。
//!
//! 首次启动引导的动图(`assets/onboarding/*.webp`)同样扫目录生成 `onboarding_clip(name)`,
//! 齐不齐由单元测试兜底(`views::clip_player` 的测试)。

use std::{env, fs, path::{Path, PathBuf}};

fn main() {
    lucide();
    onboarding();
}

/// 扫一个目录下某种扩展名的文件,返回排好序的文件名主干(不含扩展名)。
fn stems(dir: &Path, ext: &str) -> Vec<String> {
    // 目录本身要盯着:新增/删除文件都会改目录 mtime
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("读不到资源目录 {}: {e}", dir.display()))
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            (p.extension()? == ext).then(|| p.file_stem()?.to_str().map(str::to_string))?
        })
        .collect();
    names.sort();
    names
}

/// `assets/onboarding/<name>.webp` → `onboarding_clip("<name>")`
fn onboarding() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../assets/onboarding");
    let mut arms = String::new();
    for n in stems(&dir, "webp") {
        let full = dir.join(format!("{n}.webp"));
        println!("cargo:rerun-if-changed={}", full.display());
        arms.push_str(&format!("        \"{n}\" => Some(include_bytes!(r\"{}\")),\n", full.display()));
    }
    let code = format!(
        "/// 编译期生成:见 build.rs。名字即文件名主干,如 `02-waiting-dark`、`02-waiting-dark-poster`。\n\
         pub(crate) fn onboarding_clip(name: &str) -> Option<&'static [u8]> {{\n\
         \x20   match name {{\n{arms}        _ => None,\n    }}\n}}\n"
    );
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("onboarding_clips.rs");
    fs::write(&out, code).expect("写不出引导动图表");
}

fn lucide() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../assets/icons/lucide");
    let names = stems(&dir, "svg");

    let mut arms = String::new();
    for n in &names {
        let full = dir.join(format!("{n}.svg"));
        println!("cargo:rerun-if-changed={}", full.display());
        arms.push_str(&format!(
            "        \"lucide/{n}.svg\" => Some(include_bytes!(r\"{}\")),\n",
            full.display()
        ));
    }

    let code = format!(
        "/// 编译期生成:见 build.rs。名字即文件名,`lucide/<name>.svg`。\n\
         pub(crate) fn lucide_icon(path: &str) -> Option<&'static [u8]> {{\n\
         \x20   match path {{\n{arms}        _ => None,\n    }}\n}}\n"
    );
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("lucide_icons.rs");
    fs::write(&out, code).expect("写不出图标表");
}
