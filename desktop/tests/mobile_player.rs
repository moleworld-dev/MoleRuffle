use ruffle_core::PlayerBuilder;
use ruffle_core::backend::{
    log::LogBackend,
    navigator::{NullExecutor, NullNavigatorBackend},
};
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::tag_utils::SwfMovieData;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<String>>>);

impl LogBackend for Events {
    fn avm_trace(&self, message: &str) {
        self.0.lock().unwrap().push(message.to_owned());
    }

    fn avm_warning(&self, message: &str) {
        eprintln!("{message}");
    }
}

fn play(name: &str, frames: usize) -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scene");
    let mut executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&dir, &executor).unwrap();
    let path = dir.join(name);
    let root = SwfMovieData::from_data(
        &std::fs::read(&path).unwrap(),
        url::Url::from_file_path(path).unwrap().to_string(),
        None,
        None,
    )
    .unwrap();
    let events = Events::default();
    let player = PlayerBuilder::new()
        .with_scene_library_gc(true)
        .with_detached_loader_info(std::env::var("MOLE_DETACHED_LOADER_INFO").as_deref() != Ok("0"))
        .with_bitmap_rows(std::env::var("MOLE_BITMAP_ROWS").as_deref() != Ok("0"))
        .with_bitmap_gc(std::env::var("MOLE_BITMAP_GC").as_deref() != Ok("0"))
        .with_loader_unload_events(std::env::var("MOLE_LOADER_UNLOAD").as_deref() != Ok("0"))
        .with_movie(root)
        .with_autoplay(true)
        .with_navigator(navigator)
        .with_log(events.clone())
        .build();
    let mut times = Vec::new();
    let mut peak = 0;
    for _ in 0..frames {
        let mut p = player.lock().unwrap();
        if p.preload(&mut ExecutionLimit::none()) {
            let now = std::time::Instant::now();
            p.run_frame();
            times.push(now.elapsed().as_micros());
            peak = peak.max(p.tracked_bitmap_bytes().unwrap_or(0));
        }
        drop(p);
        executor.run();
    }
    if name == "RowCopy.swf" {
        for (label, values) in [("复制", &times[4..40]), ("混合", &times[44..80])] {
            let mut sample = values.to_vec();
            sample.sort_unstable();
            eprintln!("{label} 中位 {} 微秒，P95 {} 微秒", sample[18], sample[34]);
        }
    }
    times.sort_unstable();
    eprintln!(
        "帧数 {}，总计 {} 微秒，P95 {} 微秒，最大 {} 微秒",
        times.len(),
        times.iter().sum::<u128>(),
        times[times.len() * 95 / 100],
        times.last().unwrap()
    );
    if name == "PixelChurn.swf" {
        let mut p = player.lock().unwrap();
        if let Some(live) = p.tracked_bitmap_bytes() {
            eprintln!(
                "帧末峰值 {peak} 字节，结束时 {live} 字节，堆 {:?}",
                p.gc_object_count()
            );
            // 在自然帧循环中检验上限，最后才允许强制回收验证记账归零。
            assert!((2 * 1024 * 1024..=64 * 1024 * 1024).contains(&peak));
            p.force_gc();
            assert_eq!(p.tracked_bitmap_bytes(), Some(0));
        }
    }
    let result = events.0.lock().unwrap().clone();
    result
}

#[test]
fn return_map() {
    assert_eq!(play("ReturnMap.swf", 16), ["calls=1 events=1 children=0"]);
}

#[test]
fn pixel_churn() {
    assert_eq!(play("PixelChurn.swf", 100), ["done"]);
}

#[test]
fn row_copy() {
    // 上游 0c6a734da 按 Flash Player 的 256 分母混合。用独立的整数运算
    // 计算半透明蓝覆盖不透明红 40 次的结果，逐次向下取整。
    let (mut red, mut blue) = (255_u32, 0_u32);
    for _ in 0..40 {
        red /= 2;
        blue = 128 + blue / 2;
    }
    let last = format!("ff00ff00 ff{red:02x}00{blue:02x} ffffffff ffff0000");
    assert_eq!(
        play("RowCopy.swf", 82),
        [
            "ff00ff00 800000ff ffffffff ffff0000",
            "ff00ff00 ff7f0080 ffffffff ffff0000",
            last.as_str(),
        ]
    );
}

#[test]
fn detached_first_frame() {
    assert_eq!(
        play("Detached.swf", 16),
        ["detached=true owner=true", "map restored"]
    );
}
