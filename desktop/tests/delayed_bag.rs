//! 用真实加载器重复创建与拆除四个延迟挂载的背包预览。
//! 此测试不连接服务器，不依赖官服资源。
use ruffle_core::PlayerBuilder;
use ruffle_core::backend::{
    log::LogBackend,
    navigator::{NullExecutor, NullNavigatorBackend},
};
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::tag_utils::{LIVE_MOVIES, SwfMovie};
use std::path::Path;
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
fn delayed_attachment_releases_old_bags_but_keeps_reparented_sprites() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scene");
    let mut executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&dir, &executor).unwrap();
    let root = SwfMovie::from_data(
        include_bytes!("scene/DelayedBag.swf"),
        url::Url::from_file_path(dir.join("DelayedBag.swf"))
            .unwrap()
            .to_string(),
        None,
    )
    .unwrap();
    let events = Events::default();
    let player = PlayerBuilder::new()
        .with_movie(root)
        .with_scene_library_gc(true)
        .with_mole_scene_lifetime(true)
        .with_mole_panel_lifetime(std::env::var("MOLE_PANEL_LIFETIME").as_deref() != Ok("0"))
        .with_detached_loader_info(true)
        .with_loader_unload_events(true)
        .with_autoplay(true)
        .with_navigator(navigator)
        .with_log(events.clone())
        .build();
    let mut samples = vec![];
    for _ in 0..600 {
        {
            let mut p = player.lock().unwrap();
            if p.preload(&mut ExecutionLimit::none()) {
                p.run_frame();
            }
        }
        executor.run();
        for message in events.0.lock().unwrap().drain(..) {
            let mut p = player.lock().unwrap();
            p.force_gc();
            p.force_gc();
            let libs = p.library_movie_count();
            let movies = LIVE_MOVIES[0].load(Ordering::Relaxed);
            if samples.len() < 2 || samples.len() == 19 {
                eprintln!(
                    "轮次/键数/有效 {message}，库 {libs}，影片 {movies}，堆 {:?}",
                    p.gc_stats()
                );
            }
            samples.push((message, libs, movies));
        }
        if samples.len() == 20 {
            break;
        }
    }
    assert_eq!(samples.len(), 20);
    for (i, (msg, libs, movies)) in samples.iter().enumerate() {
        assert_eq!(msg, &format!("{} 6 true", i + 1));
        // 根、地图、当前背包三库始终有效。加载器临时影片可先于下一轮释放。
        assert_eq!(*libs, 3);
        assert!(
            (3..=5).contains(movies),
            "第 {} 轮有 {movies} 份影片",
            i + 1
        );
    }
}
