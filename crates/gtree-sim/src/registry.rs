//! 哪些设备归 gtree 管,以及「界面该显示哪台」。
//!
//! 一台设备一个文件 `~/.gtree/sim/<udid>.json`(`GTREE_SIM_DIR` 可改)。MCP 进程(每个会话一个)和
//! 界面进程只靠这些文件互通:agent 打开设备 / 启动 App 时写 `show_at`,界面轮询看到更新就把右面板切过去。
//!
//! 一个 worktree 可以有多台(不同机型 / 系统),`selected_at` 最新的那台是它「当前」的 —— `sim_*` 工具和界面都只操作当前那台;
//! 早期版本的登记文件没有这个字段(当时一个 worktree 只有一台),读出来是 0,照样是唯一的那台。
//!
//! **只动登记过、并且名字仍以 [`NAME_PREFIX`] 开头的设备** —— 用户自己的模拟器一律不碰;
//! 用户把 gtree 的设备改了名,就当他接管了,不再管。
//!
//! 设备建在 gtree 自己的设备组里([`simctl::set_dir`])。早期版本建在 Xcode 的默认设备组,第一次用到时
//! 在新组里建一台同机型同系统的接替它([`migrate_legacy`]);旧的那台不删(用户可能在里面装了东西),只是不再管。

use crate::simctl;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const NAME_PREFIX: &str = "gtree · ";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DeviceRecord {
    pub udid: String,
    pub name: String,
    /// 这台设备属于哪个 worktree(工作目录)
    pub workdir: PathBuf,
    /// 机型名(「iPhone 16」),界面工具条显示
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub runtime: String,
    pub created_at: i64,
    pub last_used: i64,
    /// agent 请求「给用户看」的时间(打开设备、启动 App 时写);界面看到它变新就切到模拟器面板
    #[serde(default)]
    pub show_at: i64,
    /// 最近一次 agent 动作的简述(「点了 (120, 340)」),界面状态条显示
    #[serde(default)]
    pub last_action: String,
    /// 机型 id(`…SimDeviceType.iPhone-16`)。早期的登记文件没有,用到时从 simctl 补上(见 [`fill_ids`])
    #[serde(default)]
    pub device_type: String,
    /// 运行时 id(`…SimRuntime.iOS-18-4`),同上
    #[serde(default)]
    pub runtime_id: String,
    /// 被选成这个 worktree「当前」设备的时间;同一 worktree 里最大的那台是当前的
    #[serde(default)]
    pub selected_at: i64,
    /// 设备在 gtree 自己的设备组里。早期版本的登记没有这个字段(设备在 Xcode 的默认组),见 [`migrate_legacy`]
    #[serde(default)]
    pub gtree_set: bool,
    /// 这台是接替哪台旧设备的(旧设备的名字);界面据此提一句「旧设备还留在 Xcode 的设备列表里」,用户关掉提示后清空
    #[serde(default)]
    pub replaced: String,
    /// 最近一次经 gtree 启动的 App(`simctl::launch`):bundle id、进程号、启动时间。`sim_logs` / `sim_crashes` 不给 bundle_id 时用它,
    /// 动作工具靠进程号判断 App 是不是在动作后没了(崩了)
    #[serde(default)]
    pub last_app: String,
    #[serde(default)]
    pub last_pid: i64,
    #[serde(default)]
    pub last_launch_at: i64,
}

/// 同时开着的 gtree 设备最多几台(所有 worktree 合计)。每台开着吃 1–2GB 内存,超了关最久没用的。
pub const MAX_BOOTED: usize = 3;

pub fn dir() -> PathBuf {
    if let Ok(d) = std::env::var("GTREE_SIM_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".gtree").join("sim")
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn path_of(udid: &str) -> PathBuf {
    dir().join(format!("{udid}.json"))
}

pub fn save(r: &DeviceRecord) -> Result<()> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    let tmp = d.join(format!(".{}.{}.tmp", r.udid, std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(r)?)?;
    std::fs::rename(&tmp, path_of(&r.udid))?;
    Ok(())
}

pub fn list() -> Vec<DeviceRecord> {
    let Ok(rd) = std::fs::read_dir(dir()) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json") && !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| serde_json::from_slice::<DeviceRecord>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|r| !r.udid.is_empty())
        .collect()
}

/// 这个 worktree 当前的设备(`sim_*` 工具默认操作的那台)。
pub fn for_workdir(workdir: &Path) -> Option<DeviceRecord> {
    current_of(&list(), workdir).cloned()
}

/// 这个 worktree 的所有设备,当前的在前,其余按最近用过排。
pub fn all_for_workdir(workdir: &Path) -> Vec<DeviceRecord> {
    sorted_for(&list(), workdir).into_iter().cloned().collect()
}

/// 从一批登记里挑出某 worktree 的设备,当前的在前(`selected_at` 最大;一样大时看最近用过、再看后建的)。
pub fn sorted_for<'a>(records: &'a [DeviceRecord], workdir: &Path) -> Vec<&'a DeviceRecord> {
    let mut v: Vec<&DeviceRecord> = records.iter().filter(|r| same_dir(&r.workdir, workdir)).collect();
    v.sort_by_key(|r| std::cmp::Reverse((r.selected_at, r.last_used, r.created_at)));
    v
}

/// 某 worktree 当前的设备(界面拿已经读好的登记表算,不再读文件)。
pub fn current_of<'a>(records: &'a [DeviceRecord], workdir: &Path) -> Option<&'a DeviceRecord> {
    sorted_for(records, workdir).into_iter().next()
}

/// 把这台设备选成它那个 worktree 的当前设备。
pub fn select(udid: &str) {
    let Ok(bytes) = std::fs::read(path_of(udid)) else { return };
    let Ok(mut r) = serde_json::from_slice::<DeviceRecord>(&bytes) else { return };
    // 比同一 worktree 里其它几台都新(同一毫秒里连着切两次也分得出先后)
    let latest = list().iter().filter(|o| same_dir(&o.workdir, &r.workdir)).map(|o| o.selected_at).max().unwrap_or(0);
    r.selected_at = now().max(latest + 1);
    r.last_used = r.last_used.max(r.selected_at);
    let _ = save(&r);
}

/// 早期的登记文件没有机型 / 运行时 id:用 simctl 读到的补上。补了返回真(调用方存盘)。
pub fn fill_ids(r: &mut DeviceRecord, info: &simctl::DeviceInfo) -> bool {
    let mut changed = false;
    if r.device_type.is_empty() && !info.device_type.is_empty() {
        r.device_type = info.device_type.clone();
        changed = true;
    }
    if r.runtime_id.is_empty() && !info.runtime.is_empty() {
        r.runtime_id = info.runtime.clone();
        if r.runtime.is_empty() {
            r.runtime = simctl::runtime_label(&info.runtime);
        }
        changed = true;
    }
    changed
}

/// 设备名:`gtree · <项目>/<worktree> · <机型>`;同一 worktree 已有同款机型(别的系统版本)时再带上系统。
/// 早期建的设备叫 `gtree · <项目>/<worktree>`,名字不改,照样认(只看前缀)。
pub fn device_name(label: &str, model: &str, runtime: &str, same_model_exists: bool) -> String {
    if same_model_exists {
        format!("{NAME_PREFIX}{label} · {model} · {runtime}")
    } else {
        format!("{NAME_PREFIX}{label} · {model}")
    }
}

/// 超过上限时该关哪几台:`booted` 是开着的 gtree 设备(udid, 最近用过),`keep` 是刚要用的那台(不关、占一个名额)。
/// 留最近用过的,关其余。
pub fn over_limit(mut booted: Vec<(String, i64)>, keep: &str, max: usize) -> Vec<String> {
    booted.retain(|(u, _)| u != keep);
    booted.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    booted.into_iter().skip(max.saturating_sub(1)).map(|(u, _)| u).collect()
}

/// 开着的 gtree 设备超过 [`MAX_BOOTED`] 台就关掉最久没用的(`keep` 不关)。返回关掉的。
pub fn enforce_boot_limit(keep: &str) -> Vec<String> {
    let Ok(devs) = simctl::devices() else { return Vec::new() };
    let booted: Vec<(String, i64)> = list()
        .into_iter()
        .filter(|r| {
            devs.iter().any(|d| {
                d.udid.eq_ignore_ascii_case(&r.udid) && d.name.starts_with(NAME_PREFIX) && (d.booted() || d.state == "Booting")
            })
        })
        .map(|r| (r.udid, r.last_used))
        .collect();
    let off = over_limit(booted, keep, MAX_BOOTED);
    for u in &off {
        let _ = simctl::shutdown(u);
    }
    off
}

/// 这个 worktree 指定机型 + 系统的设备:已有就用那台(旧登记缺 id 的顺手补上),没有就建一台。不切当前、不启动。
pub fn ensure_variant(workdir: &Path, label: &str, ty: &simctl::DeviceType, rt: &simctl::Runtime) -> Result<DeviceRecord> {
    std::fs::create_dir_all(dir())?;
    let _lock = Lock::acquire(&dir().join(".lock"))?;
    let devs = simctl::devices()?;
    let mut same_model = false;
    for mut r in all_for_workdir(workdir) {
        // 登记了,但设备被删了 / 被用户改名接管了:忘掉
        let Some(info) = devs.iter().find(|d| d.udid.eq_ignore_ascii_case(&r.udid) && d.name.starts_with(NAME_PREFIX)) else {
            forget(&r.udid);
            continue;
        };
        if fill_ids(&mut r, info) {
            let _ = save(&r);
        }
        if r.device_type == ty.id {
            if r.runtime_id == rt.id {
                return Ok(r);
            }
            same_model = true;
        }
    }
    let name = device_name(label, &ty.name, &rt.name, same_model);
    let udid = simctl::create(&name, &ty.id, &rt.id).with_context(|| format!("create {name}"))?;
    let t = now();
    let r = DeviceRecord {
        udid,
        name,
        workdir: workdir.to_path_buf(),
        model: ty.name.clone(),
        runtime: rt.name.clone(),
        device_type: ty.id.clone(),
        runtime_id: rt.id.clone(),
        created_at: t,
        last_used: t,
        gtree_set: true,
        ..Default::default()
    };
    save(&r)?;
    Ok(r)
}

/// 早期登记的设备(`gtree_set` 为假)该怎么办。`ours` 是 gtree 设备组里的设备,`default` 是 Xcode 默认组里的。
#[derive(Debug, PartialEq)]
pub enum Legacy {
    /// 不是早期登记,或者设备已经哪儿都找不到 / 被用户改名接管了(交给别处照常「忘掉」)
    Leave,
    /// 设备其实已经在 gtree 的组里:补上标记就行
    Mark,
    /// 在默认组里、仍是 gtree 的名字:在新组里建一台同机型同系统的接替它
    Replace(simctl::DeviceInfo),
}

pub fn legacy_action(r: &DeviceRecord, ours: &[simctl::DeviceInfo], default: &[simctl::DeviceInfo]) -> Legacy {
    if r.gtree_set {
        return Legacy::Leave;
    }
    let same = |d: &&simctl::DeviceInfo| d.udid.eq_ignore_ascii_case(&r.udid);
    if ours.iter().any(|d| same(&d)) {
        return Legacy::Mark;
    }
    match default.iter().find(same) {
        Some(d) if d.name.starts_with(NAME_PREFIX) => Legacy::Replace(d.clone()),
        _ => Legacy::Leave,
    }
}

/// 一次迁移:旧设备(留在 Xcode 的默认设备组里,不删)和接替它的新设备(新建失败时为 None,之后照常建默认机型)。
#[derive(Clone, Debug)]
pub struct Migrated {
    pub old_udid: String,
    pub old_name: String,
    pub new: Option<DeviceRecord>,
}

/// 把这个 worktree 早期建在默认设备组里的设备换成 gtree 设备组里的新设备(第一次用到时调)。
/// 旧的那台:开着就关机,登记删掉(不再管),设备本身不删。新的那台沿用旧登记的名字、机型、系统和「当前」顺序。
/// 都迁过之后只读一次登记表,不调 simctl。
pub fn migrate_legacy(workdir: &Path) -> Vec<Migrated> {
    if all_for_workdir(workdir).iter().all(|r| r.gtree_set) {
        return Vec::new();
    }
    let Ok(_lock) = Lock::acquire(&dir().join(".lock")) else { return Vec::new() };
    let Ok(ours) = simctl::devices() else { return Vec::new() };
    let default = simctl::default_set::devices().unwrap_or_default();
    let mut out = Vec::new();
    for mut r in all_for_workdir(workdir) {
        match legacy_action(&r, &ours, &default) {
            Legacy::Leave => {}
            Legacy::Mark => {
                r.gtree_set = true;
                let _ = save(&r);
            }
            Legacy::Replace(old) => {
                if old.booted() || old.state == "Booting" {
                    if let Err(e) = simctl::default_set::shutdown(&old.udid) {
                        tracing::warn!("simulator: shutting down the old device {}: {e:#}", old.udid);
                    }
                }
                let ty = if r.device_type.is_empty() { old.device_type.clone() } else { r.device_type.clone() };
                let rt = if r.runtime_id.is_empty() { old.runtime.clone() } else { r.runtime_id.clone() };
                let new = match simctl::create(&r.name, &ty, &rt) {
                    Ok(udid) => {
                        let n = DeviceRecord {
                            udid,
                            device_type: ty,
                            runtime_id: rt.clone(),
                            runtime: if r.runtime.is_empty() { simctl::runtime_label(&rt) } else { r.runtime.clone() },
                            created_at: now(),
                            show_at: 0,
                            last_action: String::new(),
                            gtree_set: true,
                            replaced: old.name.clone(),
                            ..r.clone()
                        };
                        save(&n).ok().map(|_| n)
                    }
                    Err(e) => {
                        tracing::warn!("simulator: creating the replacement for {}: {e:#}", old.udid);
                        None
                    }
                };
                tracing::info!(old = %old.udid, new = ?new.as_ref().map(|n| &n.udid), "simulator: moved a device into gtree's device set");
                forget(&r.udid);
                out.push(Migrated { old_udid: old.udid, old_name: old.name, new });
            }
        }
    }
    out
}

/// 关掉「旧设备还在 Xcode 的设备列表里」的提示。
pub fn clear_replaced(udid: &str) {
    let Ok(bytes) = std::fs::read(path_of(udid)) else { return };
    let Ok(mut r) = serde_json::from_slice::<DeviceRecord>(&bytes) else { return };
    if !r.replaced.is_empty() {
        r.replaced.clear();
        let _ = save(&r);
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// 记一次 agent 动作;`show` 为真时同时请求界面把这台设备显示出来。
pub fn touch(udid: &str, action: &str, show: bool) {
    let Ok(bytes) = std::fs::read(path_of(udid)) else { return };
    let Ok(mut r) = serde_json::from_slice::<DeviceRecord>(&bytes) else { return };
    r.last_used = now();
    if !action.is_empty() {
        r.last_action = action.to_string();
    }
    if show {
        r.show_at = r.last_used;
    }
    let _ = save(&r);
}

/// 按 UDID 读一台的登记。
pub fn get(udid: &str) -> Option<DeviceRecord> {
    serde_json::from_slice(&std::fs::read(path_of(udid)).ok()?).ok()
}

/// 记下刚启动的 App(bundle id、进程号)。
pub fn note_launch(udid: &str, bundle_id: &str, pid: i64) {
    let Some(mut r) = get(udid) else { return };
    r.last_app = bundle_id.to_string();
    r.last_pid = pid;
    r.last_launch_at = now();
    let _ = save(&r);
}

/// App 被主动结束了:清掉进程号(启动时间留着,`sim_logs` 还要显示)。
pub fn forget_pid(udid: &str, bundle_id: &str) {
    let Some(mut r) = get(udid) else { return };
    if r.last_app == bundle_id && r.last_pid != 0 {
        r.last_pid = 0;
        let _ = save(&r);
    }
}

pub fn forget(udid: &str) {
    let _ = std::fs::remove_file(path_of(udid));
}

/// 这个 worktree 的设备:没有就建一台(同一 worktree 的多个会话同时调用时只建一台)。
/// 不启动 —— 启动交给调用方([`simctl::boot`])。`label` 是名字里「gtree · 」后面那段,如「myapp/feature-x」。
pub fn ensure_for_worktree(workdir: &Path, label: &str) -> Result<DeviceRecord> {
    std::fs::create_dir_all(dir())?;
    let _lock = Lock::acquire(&dir().join(".lock"))?;
    // 当前那台被删了 / 被用户改名接管了:忘掉它,轮到这个 worktree 的下一台
    while let Some(r) = for_workdir(workdir) {
        match simctl::device(&r.udid)? {
            Some(d) if d.name.starts_with(NAME_PREFIX) => return Ok(r),
            _ => forget(&r.udid),
        }
    }
    let (runtime, ty, model) = simctl::pick_default()?;
    let name = device_name(label, &model, &simctl::runtime_label(&runtime), false);
    let udid = simctl::create(&name, &ty, &runtime).with_context(|| format!("create {name}"))?;
    let t = now();
    let r = DeviceRecord {
        udid,
        name,
        workdir: workdir.to_path_buf(),
        runtime: simctl::runtime_label(&runtime),
        device_type: ty,
        runtime_id: runtime,
        model,
        created_at: t,
        last_used: t,
        gtree_set: true,
        ..Default::default()
    };
    save(&r)?;
    Ok(r)
}

/// 这台登记的设备还是不是 gtree 的(存在、名字没被改)。
pub fn still_ours(r: &DeviceRecord) -> bool {
    matches!(simctl::device(&r.udid), Ok(Some(d)) if d.name.starts_with(NAME_PREFIX))
}

/// 简单的文件锁(flock),Drop 时释放。
struct Lock(std::fs::File);

impl Lock {
    fn acquire(p: &Path) -> Result<Self> {
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(p)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        }
        Ok(Self(f))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用到 `GTREE_SIM_DIR` 的测试串行跑(环境变量是整个进程共用的)
    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn 登记表读写与按目录查() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("gtree-sim-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::env::set_var("GTREE_SIM_DIR", &d);
        let r = DeviceRecord { udid: "U1".into(), name: "gtree · a/b".into(), workdir: "/w/a".into(), ..Default::default() };
        save(&r).unwrap();
        assert_eq!(for_workdir(Path::new("/w/a")).unwrap().udid, "U1");
        assert!(for_workdir(Path::new("/w/x")).is_none());
        touch("U1", "tap", true);
        let r2 = for_workdir(Path::new("/w/a")).unwrap();
        assert!(r2.show_at > 0 && r2.last_action == "tap");
        forget("U1");
        assert!(list().is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 旧登记文件照样读_缺的id从simctl补() {
        // 早期版本写的文件:没有 device_type / runtime_id / selected_at
        let old = r#"{"udid":"OLD","name":"gtree · app/feat","workdir":"/w/app","model":"iPhone 16","runtime":"iOS 18.4","created_at":5,"last_used":9}"#;
        let mut r: DeviceRecord = serde_json::from_str(old).unwrap();
        assert_eq!((r.selected_at, r.device_type.as_str()), (0, ""));
        // 只有它一台时它就是当前的
        assert_eq!(current_of(std::slice::from_ref(&r), Path::new("/w/app")).unwrap().udid, "OLD");
        let info = simctl::DeviceInfo {
            udid: "OLD".into(),
            name: "gtree · app/feat".into(),
            state: "Shutdown".into(),
            runtime: "com.apple.CoreSimulator.SimRuntime.iOS-18-4".into(),
            device_type: "com.apple.CoreSimulator.SimDeviceType.iPhone-16".into(),
        };
        assert!(fill_ids(&mut r, &info));
        assert_eq!(r.device_type, "com.apple.CoreSimulator.SimDeviceType.iPhone-16");
        assert_eq!(r.runtime_id, "com.apple.CoreSimulator.SimRuntime.iOS-18-4");
        assert!(!fill_ids(&mut r, &info), "补过就不再改");
    }

    #[test]
    fn 当前设备取最后选中的() {
        let rec = |u: &str, wd: &str, sel: i64, used: i64| DeviceRecord {
            udid: u.into(),
            workdir: wd.into(),
            selected_at: sel,
            last_used: used,
            ..Default::default()
        };
        // 旧的那台(没选过)最近还用过,新建并选中的那台仍是当前
        let rs = vec![rec("OLD", "/w/a", 0, 500), rec("PAD", "/w/a", 300, 300), rec("X", "/w/b", 900, 900)];
        assert_eq!(current_of(&rs, Path::new("/w/a")).unwrap().udid, "PAD");
        let order: Vec<&str> = sorted_for(&rs, Path::new("/w/a")).iter().map(|r| r.udid.as_str()).collect();
        assert_eq!(order, ["PAD", "OLD"]);
        assert!(current_of(&rs, Path::new("/w/none")).is_none());
        // 都没选过(旧数据)时按最近用过
        let rs = vec![rec("A", "/w/a", 0, 1), rec("B", "/w/a", 0, 2)];
        assert_eq!(current_of(&rs, Path::new("/w/a")).unwrap().udid, "B");
    }

    #[test]
    fn 选中写进登记文件() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("gtree-sim-sel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::env::set_var("GTREE_SIM_DIR", &d);
        for u in ["S1", "S2"] {
            save(&DeviceRecord { udid: u.into(), workdir: "/w/sel".into(), ..Default::default() }).unwrap();
        }
        select("S1");
        assert_eq!(for_workdir(Path::new("/w/sel")).unwrap().udid, "S1");
        select("S2");
        assert_eq!(for_workdir(Path::new("/w/sel")).unwrap().udid, "S2");
        assert_eq!(all_for_workdir(Path::new("/w/sel")).len(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 旧登记的设备在新建别的机型后不失联() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("gtree-sim-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::env::set_var("GTREE_SIM_DIR", &d);
        // 早期版本的文件(没有新字段),名字也是旧的「gtree · <项目>」
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("OLD.json"),
            r#"{"udid":"OLD","name":"gtree · app","workdir":"/w/mig","model":"iPhone 16","runtime":"iOS 18.4","created_at":5,"last_used":9}"#,
        )
        .unwrap();
        assert_eq!(for_workdir(Path::new("/w/mig")).unwrap().udid, "OLD");
        // 新建一台 iPad(刚建的最近用过),选成当前
        save(&DeviceRecord { udid: "PAD".into(), workdir: "/w/mig".into(), created_at: now(), last_used: now(), ..Default::default() }).unwrap();
        select("PAD");
        assert_eq!(for_workdir(Path::new("/w/mig")).unwrap().udid, "PAD");
        // 旧的还在,切回去就是当前的
        assert_eq!(all_for_workdir(Path::new("/w/mig")).iter().map(|r| r.udid.as_str()).collect::<Vec<_>>(), ["PAD", "OLD"]);
        select("OLD");
        let cur = for_workdir(Path::new("/w/mig")).unwrap();
        assert_eq!((cur.udid.as_str(), cur.name.as_str()), ("OLD", "gtree · app"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn info(udid: &str, name: &str, state: &str) -> simctl::DeviceInfo {
        simctl::DeviceInfo {
            udid: udid.into(),
            name: name.into(),
            state: state.into(),
            runtime: "com.apple.CoreSimulator.SimRuntime.iOS-18-4".into(),
            device_type: "com.apple.CoreSimulator.SimDeviceType.iPhone-16".into(),
        }
    }

    #[test]
    fn 迁移判断_只换默认组里仍叫gtree的旧设备() {
        let old = DeviceRecord { udid: "OLD".into(), name: "gtree · app".into(), workdir: "/w/a".into(), ..Default::default() };
        let mine = info("OLD", "gtree · app", "Booted");
        // 在默认组、名字没改:建新的接替
        assert_eq!(legacy_action(&old, &[], &[mine.clone()]), Legacy::Replace(mine.clone()));
        // udid 大小写不同照样认
        let lower = DeviceRecord { udid: "old".into(), ..old.clone() };
        assert!(matches!(legacy_action(&lower, &[], &[mine.clone()]), Legacy::Replace(_)));
        // 其实已经在 gtree 的组里(早期登记、后来手动挪过):只补标记
        assert_eq!(legacy_action(&old, &[mine.clone()], &[]), Legacy::Mark);
        // 用户改了名 = 接管了:不动(别处会把登记忘掉)
        assert_eq!(legacy_action(&old, &[], &[info("OLD", "My Phone", "Shutdown")]), Legacy::Leave);
        // 哪儿都没有(被删了):不动
        assert_eq!(legacy_action(&old, &[], &[info("X", "gtree · x", "Shutdown")]), Legacy::Leave);
        // 新登记(已在 gtree 的组)永远不动,哪怕默认组里碰巧有同 udid 的
        let new = DeviceRecord { gtree_set: true, ..old.clone() };
        assert_eq!(legacy_action(&new, &[], &[mine]), Legacy::Leave);
    }

    #[test]
    fn 旧登记文件读出来是早期的_新建的带标记() {
        let old = r#"{"udid":"OLD","name":"gtree · app","workdir":"/w/app","created_at":5,"last_used":9}"#;
        let r: DeviceRecord = serde_json::from_str(old).unwrap();
        assert!(!r.gtree_set && r.replaced.is_empty());
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("gtree-sim-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::env::set_var("GTREE_SIM_DIR", &d);
        // 这个 worktree 的登记全是新的:不调 simctl、什么都不做
        save(&DeviceRecord { udid: "N1".into(), workdir: "/w/n".into(), gtree_set: true, replaced: "gtree · n".into(), ..Default::default() }).unwrap();
        assert!(migrate_legacy(Path::new("/w/n")).is_empty());
        assert!(migrate_legacy(Path::new("/w/none")).is_empty());
        clear_replaced("N1");
        assert!(for_workdir(Path::new("/w/n")).unwrap().replaced.is_empty());
        assert_eq!(simctl::set_dir(), d.join("devices"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 设备名带机型_同款再带系统() {
        assert_eq!(device_name("app/feat", "iPhone 16", "iOS 18.4", false), "gtree · app/feat · iPhone 16");
        assert_eq!(device_name("app", "iPhone 16", "iOS 17.5", true), "gtree · app · iPhone 16 · iOS 17.5");
        assert!(device_name("a", "b", "c", false).starts_with(NAME_PREFIX));
    }

    #[test]
    fn 超过上限关最久没用的() {
        let b = |v: &[(&str, i64)]| v.iter().map(|(u, t)| (u.to_string(), *t)).collect::<Vec<_>>();
        // 上限 3:新的这台占一个名额,其余留最近用过的 2 台
        assert_eq!(over_limit(b(&[("A", 1), ("B", 5), ("C", 3), ("NEW", 0)]), "NEW", 3), ["A"]);
        assert!(over_limit(b(&[("A", 1), ("NEW", 0)]), "NEW", 3).is_empty());
        let mut off = over_limit(b(&[("A", 1), ("B", 2), ("C", 3), ("D", 4)]), "NEW", 3);
        off.sort();
        assert_eq!(off, ["A", "B"]);
    }
}
