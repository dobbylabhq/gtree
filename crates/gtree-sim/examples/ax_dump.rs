//! 打印设备前台 App 的无障碍树(调试 `ax` 用):`cargo run -p gtree-sim --example ax_dump <udid> [x y]`
//! 不带坐标打整棵树(原始的,不过滤)和过滤后给 agent 看的清单;带坐标只查那一点。
fn main() {
    let mut args = std::env::args().skip(1);
    let udid = args.next().expect("udid");
    let xy: Vec<f32> = args.filter_map(|a| a.parse().ok()).collect();
    if let [x, y] = xy[..] {
        let t = std::time::Instant::now();
        let e = gtree_sim::ax::at_point(&udid, x, y).expect("at_point");
        println!("{:?} in {:?}", e, t.elapsed());
        return;
    }
    let t = std::time::Instant::now();
    let all = gtree_sim::ax::describe(&udid).expect("describe");
    let took = t.elapsed();
    for e in &all {
        println!("{}{} {:?} sub={:?} val={:?} id={:?} {:?} enabled={}", "  ".repeat(e.depth), e.role, e.label, e.subrole, e.value, e.identifier, e.frame, e.enabled);
    }
    println!("--- {} elements in {:?}", all.len(), took);
    let screen = all.first().map(|a| (a.frame.w, a.frame.h)).unwrap_or((0.0, 0.0));
    for e in gtree_sim::ax::visible(&all, screen) {
        println!("{}", gtree_sim::ax::line(&e));
    }
}
