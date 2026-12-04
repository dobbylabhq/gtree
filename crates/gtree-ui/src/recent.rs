//! 最近打开的 workspace 持久化(MRU),存于 ~/.gtree/recent.json。

use std::path::{Path, PathBuf};

const MAX_RECENT: usize = 12;

fn store_path() -> Option<PathBuf> {
    // 指定了账本位置(测试 / 演示用的临时账本)时,最近列表也放在它旁边 ——
    // 否则临时仓库会进真实的最近列表,协作视图再把它补登记进真实账本
    if let Some(db) = std::env::var_os("GTREE_DB") {
        return Some(PathBuf::from(db).with_file_name("recent.json"));
    }
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join(".gtree");
    std::fs::create_dir_all(&dir).ok();
    Some(dir.join("recent.json"))
}

/// 读取最近列表(最新在前;过滤掉已不存在的路径)。
pub fn load() -> Vec<PathBuf> {
    let Some(p) = store_path() else {
        return vec![];
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|v| {
            v.into_iter()
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .collect()
        })
        .unwrap_or_default()
}

/// 把 path 置顶加入最近列表(去重,限长)。
pub fn add(path: &Path) {
    let Some(store) = store_path() else {
        return;
    };
    let mut list = load();
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(MAX_RECENT);
    let strs: Vec<String> = list
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    if let Ok(json) = serde_json::to_string_pretty(&strs) {
        let _ = std::fs::write(store, json);
    }
}
