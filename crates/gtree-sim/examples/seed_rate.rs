//! 量设备主屏每秒更新几次(调画面性能用):`cargo run --release -p gtree-sim --example seed_rate <udid> [秒]`
//! 实测:系统动画(打开 App、回主屏)时约 60 次/秒;拖动 / 滚动时跟着触摸事件的频率走。
fn main() {
    let udid = std::env::args().nth(1).expect("udid");
    let secs: u64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(3);
    let d = gtree_sim::display::Display::open(&udid).expect("open");
    let start = std::time::Instant::now();
    let (mut last, mut n) = (d.seed(), 0u32);
    while start.elapsed().as_secs() < secs {
        let s = d.seed();
        if s != last {
            n += 1;
            last = s;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    println!("seed 变化 {:.1} 次/秒", n as f64 / secs as f64);
}
