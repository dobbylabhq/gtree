//! 手机看图:`GET /api/file`(终端里点到的图片路径)和 `GET /api/image`(改动页的改前 / 改后)。
//! 只出图片;路径 canonicalize 之后必须落在已知 worktree、系统临时目录、`~/.claude` 之内。

use std::io::Cursor;
use std::path::{Path, PathBuf};

/// 单个图片文件上限
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Svg,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImgErr {
    NotFound,
    Forbidden,
    /// 不是图片
    Unsupported,
    TooLarge,
    /// 图片坏了 / 解不开
    Bad,
}

impl ImgErr {
    pub fn status(&self) -> (u16, &'static str) {
        match self {
            ImgErr::NotFound => (404, "not_found"),
            ImgErr::Forbidden => (403, "forbidden"),
            ImgErr::Unsupported => (415, "unsupported_type"),
            ImgErr::TooLarge => (413, "too_large"),
            ImgErr::Bad => (422, "bad_image"),
        }
    }
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some(Kind::Png),
        "jpg" | "jpeg" => Some(Kind::Jpeg),
        "gif" => Some(Kind::Gif),
        "webp" => Some(Kind::Webp),
        "svg" => Some(Kind::Svg),
        _ => None,
    }
}

/// 除了 worktree 之外一直允许的目录:系统临时目录(Claude 截图常放这里)、`~/.claude`。
pub fn extra_roots() -> Vec<PathBuf> {
    let mut v = vec![std::env::temp_dir(), PathBuf::from("/tmp")];
    if let Some(h) = std::env::var_os("HOME") {
        v.push(PathBuf::from(h).join(".claude"));
    }
    v
}

/// `path`(已 canonicalize)在不在某个根之内(根也先 canonicalize:`/tmp` 实际是 `/private/tmp`)。
pub fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| path.starts_with(&r))
}

/// 原始路径 → 落到磁盘上的真实路径。相对路径按 `cwd`;`~/` 展开。不存在返回 None。
pub fn resolve(raw: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let p = if let Some(rest) = raw.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME")?).join(rest)
    } else {
        PathBuf::from(raw)
    };
    let p = if p.is_absolute() { p } else { cwd?.join(p) };
    p.canonicalize().ok()
}

/// 检查并读出一个文件:允许的位置 → 图片类型 → 大小。
pub fn read_checked(real: &Path, roots: &[PathBuf]) -> Result<(Kind, Vec<u8>), ImgErr> {
    if !inside(real, roots) {
        return Err(ImgErr::Forbidden);
    }
    let kind = kind_of(real).ok_or(ImgErr::Unsupported)?;
    let md = std::fs::metadata(real).map_err(|_| ImgErr::NotFound)?;
    if !md.is_file() {
        return Err(ImgErr::NotFound);
    }
    if md.len() > MAX_BYTES {
        return Err(ImgErr::TooLarge);
    }
    Ok((kind, std::fs::read(real).map_err(|_| ImgErr::NotFound)?))
}

fn reader(bytes: &[u8], fmt: image::ImageFormat) -> image::ImageReader<Cursor<&[u8]>> {
    let mut r = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    // 防「解压炸弹」:一张几十 KB 的图可以声明几万 × 几万像素
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    r.limits(limits);
    r
}

/// 按宽度 `w` 缩小(只缩不放);svg 原样。返回 (Content-Type, 内容)。
pub fn render(bytes: Vec<u8>, kind: Kind, w: Option<u32>) -> Result<(&'static str, Vec<u8>), ImgErr> {
    let (ct, fmt) = match kind {
        Kind::Svg => return Ok(("image/svg+xml", bytes)),
        Kind::Png => ("image/png", image::ImageFormat::Png),
        Kind::Jpeg => ("image/jpeg", image::ImageFormat::Jpeg),
        Kind::Gif => ("image/gif", image::ImageFormat::Gif),
        Kind::Webp => ("image/webp", image::ImageFormat::WebP),
    };
    let Some(w) = w.map(|w| w.clamp(16, 8192)) else { return Ok((ct, bytes)) };
    // 解码前先看尺寸:不比目标宽就原样返回,不白解码
    let (iw, ih) = reader(&bytes, fmt).into_dimensions().map_err(|_| ImgErr::Bad)?;
    if iw <= w {
        return Ok((ct, bytes));
    }
    let img = reader(&bytes, fmt).decode().map_err(|_| ImgErr::Bad)?;
    let nh = ((ih as u64 * w as u64) / iw as u64).max(1) as u32;
    let small = img.resize_exact(w, nh, image::imageops::FilterType::Triangle);
    let mut out = Vec::new();
    // jpeg 仍出 jpeg(没有透明度);其余(含 gif 的第一帧、webp)出 png,不丢透明
    let (ct, out_fmt, small) = if kind == Kind::Jpeg {
        ("image/jpeg", image::ImageFormat::Jpeg, image::DynamicImage::ImageRgb8(small.to_rgb8()))
    } else {
        ("image/png", image::ImageFormat::Png, small)
    };
    small.write_to(&mut Cursor::new(&mut out), out_fmt).map_err(|_| ImgErr::Bad)?;
    Ok((ct, out))
}

/// `GET /api/image` 的 `file`:worktree 里的相对路径,不许绝对、不许 `..`。
pub fn safe_rel(file: &str) -> bool {
    !file.is_empty()
        && !file.contains('\0')
        && Path::new(file).components().all(|c| matches!(c, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gtree-remote-img-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 128]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn 类型与路径安全() {
        assert_eq!(kind_of(Path::new("a/B.PNG")), Some(Kind::Png));
        assert_eq!(kind_of(Path::new("a.jpeg")), Some(Kind::Jpeg));
        assert_eq!(kind_of(Path::new("a.svg")), Some(Kind::Svg));
        assert_eq!(kind_of(Path::new("a.txt")), None);
        assert!(safe_rel("a/b.png") && !safe_rel("../a.png") && !safe_rel("/a.png") && !safe_rel("a/../../b.png") && !safe_rel(""));
    }

    #[test]
    fn 相对路径按_cwd_绝对路径原样() {
        let d = tmpdir("resolve");
        std::fs::write(d.join("a.png"), png(4, 4)).unwrap();
        assert_eq!(resolve("a.png", Some(&d)), Some(d.join("a.png")));
        assert_eq!(resolve(d.join("a.png").to_str().unwrap(), None), Some(d.join("a.png")));
        assert_eq!(resolve("a.png", None), None);
        assert_eq!(resolve("nope.png", Some(&d)), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn 位置限制_含符号链接和点点() {
        let d = tmpdir("roots");
        let inner = d.join("wt");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(d.join("outside.png"), png(2, 2)).unwrap();
        std::fs::write(inner.join("ok.png"), png(2, 2)).unwrap();
        let roots = vec![inner.clone()];
        let ok = resolve("ok.png", Some(&inner)).unwrap();
        assert!(read_checked(&ok, &roots).is_ok());
        let esc = resolve("../outside.png", Some(&inner)).unwrap();
        assert_eq!(read_checked(&esc, &roots).unwrap_err(), ImgErr::Forbidden);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("outside.png"), inner.join("link.png")).unwrap();
            let l = resolve("link.png", Some(&inner)).unwrap();
            assert_eq!(read_checked(&l, &roots).unwrap_err(), ImgErr::Forbidden);
        }
        // 同前缀的兄弟目录不算「里面」
        std::fs::create_dir_all(d.join("wt2")).unwrap();
        std::fs::write(d.join("wt2/x.png"), png(2, 2)).unwrap();
        let sib = resolve("../wt2/x.png", Some(&inner)).unwrap();
        assert_eq!(read_checked(&sib, &roots).unwrap_err(), ImgErr::Forbidden);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn 非图片_过大() {
        let d = tmpdir("types");
        std::fs::write(d.join("a.txt"), "hi").unwrap();
        let r = vec![d.clone()];
        assert_eq!(read_checked(&d.join("a.txt"), &r).unwrap_err(), ImgErr::Unsupported);
        let big = std::fs::File::create(d.join("big.png")).unwrap();
        big.set_len(MAX_BYTES + 1).unwrap();
        assert_eq!(read_checked(&d.join("big.png"), &r).unwrap_err(), ImgErr::TooLarge);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn 缩放_只缩不放_svg原样() {
        let src = png(400, 200);
        let (ct, out) = render(src.clone(), Kind::Png, Some(100)).unwrap();
        assert_eq!(ct, "image/png");
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (100, 50));
        assert_eq!(img.to_rgba8().get_pixel(5, 5).0[3], 128, "透明度要保留");
        assert_eq!(render(src.clone(), Kind::Png, Some(800)).unwrap().1, src);
        assert_eq!(render(src.clone(), Kind::Png, None).unwrap().1, src);
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec();
        assert_eq!(render(svg.clone(), Kind::Svg, Some(10)).unwrap(), ("image/svg+xml", svg));
        assert_eq!(render(b"not an image".to_vec(), Kind::Png, Some(50)).unwrap_err(), ImgErr::Bad);
    }

    #[test]
    fn jpeg缩放仍是jpeg() {
        let img = image::RgbImage::from_pixel(300, 300, image::Rgb([10, 200, 10]));
        let mut j = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut Cursor::new(&mut j), image::ImageFormat::Jpeg).unwrap();
        let (ct, out) = render(j, Kind::Jpeg, Some(100)).unwrap();
        assert_eq!(ct, "image/jpeg");
        assert_eq!(image::load_from_memory(&out).unwrap().width(), 100);
    }
}
