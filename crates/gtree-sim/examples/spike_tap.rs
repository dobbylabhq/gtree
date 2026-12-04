//! spike(iOS App 可行性验证):点模拟器屏幕上的一点(点坐标),可选按住毫秒数。
//! `GTREE_SIM_DIR=<临时目录> cargo run -p gtree-sim --example spike_tap <udid> <x> <y> [按住毫秒]`
//! 设备在 Xcode 默认设备组里也能找到(display::find_device 会回落到默认组);GTREE_SIM_DIR 指到临时目录,别碰 ~/.gtree/sim。
use gtree_sim::hid::{touch, Phase};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (x, y): (f32, f32) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let hold: u64 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(120);
    touch(&a[0], Phase::Down, x, y).expect("down");
    std::thread::sleep(std::time::Duration::from_millis(hold));
    touch(&a[0], Phase::Up, x, y).expect("up");
}
