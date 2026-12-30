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
    exercise(true, 100);
    exercise(false, 20);
}

fn exercise(loaded: bool, rounds: usize) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scene");
    // 可选的离线预览只从独立样例目录读取，主仓不包含游戏素材。
    let external = std::env::var_os("MOLE_BAG_PREVIEW_DIR").filter(|_| loaded);
    let mode = if external.is_some() {
        "local"
    } else if loaded {
        "yes"
    } else {
        "no"
    };
    let dir = external.map(std::path::PathBuf::from).unwrap_or(dir);
    let mut executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&dir, &executor).unwrap();
    let mut root = SwfMovie::from_data(
        include_bytes!("scene/DelayedBag.swf"),
        url::Url::from_file_path(dir.join("DelayedBag.swf"))
            .unwrap()
            .to_string(),
        None,
    )
    .unwrap();
    root.append_parameters([
        ("rounds".into(), rounds.to_string()),
        ("previews".into(), mode.into()),
    ]);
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
    for _ in 0..rounds * 30 {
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
            if samples.len() < 2 || samples.len() == 9 || samples.len() + 1 == rounds {
                eprintln!(
                    "轮次/键数/有效 {message}，库 {libs}，影片 {movies}，堆 {:?}",
                    p.gc_stats()
                );
            }
            samples.push((message, libs, movies, p.gc_stats().1));
        }
        if samples.len() == rounds {
            break;
        }
    }
    assert_eq!(samples.len(), rounds);
    for (i, (msg, libs, movies, heap)) in samples.iter().enumerate() {
        assert_eq!(msg, &format!("{} 6 true", i + 1));
        // 根、地图、当前背包和四个独立子域，不能多留旧预览。
        let expected = if loaded { 7 } else { 3 };
        assert_eq!(*libs, expected);
        if i >= 10 {
            assert!(
                *heap <= samples[9].3 + 2048,
                "预热后第 {} 轮堆增长过多",
                i + 1
            );
        }
        assert!(
            (expected..=expected + 2).contains(movies),
            "第 {} 轮有 {movies} 份影片",
            i + 1
        );
    }
}
