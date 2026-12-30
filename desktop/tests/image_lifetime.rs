//! 独立进程统计外部图片和未加载的 LoaderInfo，不与其他影片共享计数器。
//! MOLE_IMAGE_LIBRARY_GC=0 或 MOLE_SCENE_GC=0 可复现旧行为，本测试应失败。
use ruffle_core::PlayerBuilder;
use ruffle_core::backend::log::LogBackend;
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::tag_utils::{LIVE_MOVIES, SwfMovie};
use std::sync::{Arc, Mutex, atomic::Ordering};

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

#[test]
fn unloaded_image_and_empty_domain_query() {
    if std::env::var_os("MOLE_IMAGE_LIBRARY_GC").is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .env("MOLE_IMAGE_LIBRARY_GC", "1")
            .args(["--nocapture", "--test-threads=1"])
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    let movie = SwfMovie::from_data(
        include_bytes!("scene/ImageLifetime.swf"),
        "file:///ImageLifetime.swf".into(),
        None,
    )
    .unwrap();
    let events = Events::default();
    let player = PlayerBuilder::new()
        .with_scene_library_gc(std::env::var("MOLE_SCENE_GC").as_deref() != Ok("0"))
        .with_bitmap_gc(true)
        .with_loader_unload_events(true)
        .with_movie(movie)
        .with_log(events.clone())
        .with_autoplay(true)
        .build();
    let mut player = player.lock().unwrap();
    let mut records = Vec::new();
    for _ in 0..800 {
        if !player.preload(&mut ExecutionLimit::none()) {
            continue;
        }
        player.run_frame();
        for message in events.0.lock().unwrap().drain(..) {
            player.force_gc();
            let sample = (
                player.library_movie_count(),
                LIVE_MOVIES[0].load(Ordering::Relaxed),
                player.tracked_bitmap_bytes().unwrap(),
            );
            if records.len() < 4 || records.len() >= 200 {
                eprintln!(
                    "{message} 库/影片/像素字节 {sample:?} 堆 {:?}",
                    player.gc_stats()
                );
            }
            let expected = match records.len() {
                0 => "base",
                1 => "empty",
                n if n % 2 == 0 => "loaded",
                _ => "unloaded",
            };
            assert_eq!(message, expected);
            records.push(sample);
        }
        if records.len() == 202 {
            break;
        }
    }
    assert_eq!(records.len(), 202);
    let (libs, _, bytes) = records[0];
    assert_eq!(records[1].0, libs, "读取空域不能注册新资源库");
    for pair in records[2..].chunks_exact(2) {
        assert_eq!(pair[0].0, libs + 1);
        assert_eq!(pair[0].2, bytes + 32 * 16 * 4);
        assert_eq!(
            pair[1], records[1],
            "卸载后应释放图片库、加载器占位影片及像素"
        );
    }
}
