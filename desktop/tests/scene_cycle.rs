//! 本地 AVM2 加载回归。单独的测试进程独占 LIVE_MOVIES 计数。
//! MOLE_SCENE_GC=0 可做反向验证，原有强引用会让本测试失败。
use ruffle_core::PlayerBuilder;
use ruffle_core::backend::{
    log::LogBackend,
    navigator::{NullExecutor, NullNavigatorBackend},
};
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::tag_utils::{LIVE_MOVIES, SwfMovieData};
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
fn unload_100_scenes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scene");
    let mut executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&dir, &executor).unwrap();
    let root = SwfMovieData::from_data(
        include_bytes!("scene/Cycle.swf"),
        url::Url::from_file_path(dir.join("Cycle.swf"))
            .unwrap()
            .to_string(),
        None,
        None,
    )
    .unwrap();
    let events = Events::default();
    let builder = PlayerBuilder::new();
    let builder = if std::env::var("MOLE_SCENE_GC").as_deref() == Ok("0") {
        // 不调用开关，验证其它宿主得到的引擎默认行为。
        builder
    } else {
        builder
            .with_scene_library_gc(true)
            .with_detached_loader_info(true)
            .with_loader_unload_events(true)
    };
    let player = builder
        .with_movie(root)
        .with_autoplay(true)
        .with_navigator(navigator)
        .with_log(events.clone())
        .build();
    let mut completed = 0;
    let mut samples = Vec::new();
    let mut baseline = None;
    for _ in 0..1000 {
        {
            let mut player = player.lock().unwrap();
            if player.preload(&mut ExecutionLimit::none()) {
                player.run_frame();
                if baseline.is_none() {
                    player.force_gc();
                    baseline = Some((
                        player.library_movie_count(),
                        LIVE_MOVIES[0].load(Ordering::Relaxed),
                    ));
                }
            }
        }
        executor.run();
        for message in events.0.lock().unwrap().drain(..) {
            completed += 1;
            assert_eq!(message, format!("unloaded {completed}"));
            let mut player = player.lock().unwrap();
            player.force_gc();
            let libs = player.library_movie_count();
            let movies = LIVE_MOVIES[0].load(Ordering::Relaxed);
            let bytes = LIVE_MOVIES[1].load(Ordering::Relaxed);
            if completed == 1 || completed % 10 == 0 {
                eprintln!(
                    "卸载 {completed} 次，库 {libs}，影片 {movies}，影片字节 {bytes}，堆 {:?}",
                    player.gc_object_count()
                );
            }
            samples.push((libs, movies));
        }
        if completed == 100 {
            break;
        }
    }
    assert_eq!(completed, 100, "加载、卸载循环未完成");
    let (libs, movies) = baseline.unwrap();
    // 首个子域有一个外部类引用，释放后应精确回到场景加载前的数量。
    for (index, actual) in samples.into_iter().enumerate() {
        let kept = usize::from(index < 49);
        assert_eq!(
            actual,
            (libs + kept, movies + kept),
            "第 {} 次卸载后的库数和影片数",
            index + 1
        );
    }
}
