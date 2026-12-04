//! 应用级偏好:`~/.gtree/settings.json`(形如 `{"language":"ja"}`)。
//!
//! 只放「用户在设置面板里选过的东西」。读写失败一律静默 —— 偏好丢了就按默认来,
//! 不值得为它弹错误、更不能 panic。写的时候整份读出来改一个键再写回,
//! 不认识的键原样保留(以后加设置项、或新旧版本混用都不会互相抹掉)。

use std::path::PathBuf;

pub fn path() -> Option<PathBuf> {
    Some(path_in(&PathBuf::from(std::env::var_os("HOME")?)))
}

/// `<home>/.gtree/settings.json`。给要指定 HOME 的调用方(`claude_integration` 的测试用临时 HOME)。
pub fn path_in(home: &std::path::Path) -> PathBuf {
    home.join(".gtree").join("settings.json")
}

fn read_all() -> serde_json::Map<String, serde_json::Value> {
    path().map(|p| read_all_at(&p)).unwrap_or_default()
}

fn read_all_at(p: &std::path::Path) -> serde_json::Map<String, serde_json::Value> {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| match v {
            serde_json::Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// 读一个字符串值。没有、不是字符串、文件坏了都是 None。
pub fn get_str(key: &str) -> Option<String> {
    read_all().get(key)?.as_str().map(str::to_string)
}

/// 读一个整数值。没有、不是整数、文件坏了都是 None。
pub fn get_i64(key: &str) -> Option<i64> {
    read_all().get(key)?.as_i64()
}

/// 写一个字符串值。
pub fn set_str(key: &str, value: &str) {
    set(key, serde_json::Value::String(value.to_string()));
}

/// 写一个整数值。
pub fn set_i64(key: &str, value: i64) {
    set(key, serde_json::Value::from(value));
}

/// 读指定文件里的一个值(任意 JSON)。
pub fn get_at(p: &std::path::Path, key: &str) -> Option<serde_json::Value> {
    read_all_at(p).remove(key)
}

/// 写一个值(先写临时文件再改名,写到一半崩了也不会留下半个 JSON)。
fn set(key: &str, value: serde_json::Value) {
    let Some(p) = path() else { return };
    set_at(&p, key, value);
}

/// 往指定文件写一个值,其余键原样保留。
pub fn set_at(p: &std::path::Path, key: &str, value: serde_json::Value) {
    let p = p.to_path_buf();
    let mut all = read_all_at(&p);
    all.insert(key.to_string(), value);
    let Ok(bytes) = serde_json::to_vec_pretty(&serde_json::Value::Object(all)) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}
