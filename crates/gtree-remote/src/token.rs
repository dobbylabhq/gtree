//! 连接码:256 位随机数(64 位十六进制),存在 `~/.gtree/` 下,权限 600。

use std::io::Write;
use std::path::Path;

use rand_core::{OsRng, RngCore};
use subtle::ConstantTimeEq;

/// 新的连接码:32 字节随机数的十六进制。
pub fn generate() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// 是不是合法的连接码(64 位十六进制)。文件被改坏了就当没有,重新生成。
pub fn is_valid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// 常量时间比较(不因为前几位对了而更快返回)。
pub fn matches(expected: &str, given: &str) -> bool {
    expected.as_bytes().ct_eq(given.as_bytes()).into()
}

/// 读已有的连接码;没有 / 坏了就生成一个新的存下来。
pub fn load_or_create(path: &Path) -> std::io::Result<String> {
    if let Ok(s) = std::fs::read_to_string(path) {
        let s = s.trim().to_string();
        if is_valid(&s) {
            tighten(path);
            return Ok(s);
        }
    }
    regenerate(path)
}

/// 换一个新的连接码并存下(旧的立刻作废)。
pub fn regenerate(path: &Path) -> std::io::Result<String> {
    let t = generate();
    write_secret(path, &t)?;
    Ok(t)
}

/// 文件权限收紧到 600(以前别的版本 / 手工建的可能更宽)。
fn tighten(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let _ = path;
}

/// 把一段机密(连接码、中继注册密钥)写成权限 600 的文件。
pub fn write_secret(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // 先写临时文件再换名:不会留下「写了一半」的连接码;文件一出生就是 600
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(content.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gtree-remote-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("remote-token")
    }

    #[test]
    fn 连接码是256位且每次不同() {
        let (a, b) = (generate(), generate());
        assert!(is_valid(&a) && is_valid(&b));
        assert_ne!(a, b);
    }

    #[test]
    fn 比较只认完全相同的() {
        let t = generate();
        assert!(matches(&t, &t.clone()));
        assert!(!matches(&t, &generate()));
        assert!(!matches(&t, &t[..63]));
        assert!(!matches(&t, ""));
    }

    #[test]
    fn 存盘权限600且重读一致重新生成后变() {
        let p = tmp("perm");
        let a = load_or_create(&p).unwrap();
        assert_eq!(load_or_create(&p).unwrap(), a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let b = regenerate(&p).unwrap();
        assert_ne!(a, b);
        assert_eq!(load_or_create(&p).unwrap(), b);
        // 坏文件当没有
        std::fs::write(&p, "oops").unwrap();
        assert!(is_valid(&load_or_create(&p).unwrap()));
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
