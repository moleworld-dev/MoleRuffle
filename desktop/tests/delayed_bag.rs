//! 用真实加载器重复创建与拆除四个延迟挂载的背包预览。
//! 此测试不连接服务器，不依赖官服资源。
mod scene;

use ruffle_core::PlayerBuilder;
use ruffle_core::backend::{
    log::LogBackend,
    navigator::{NullExecutor, NullNavigatorBackend},
};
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
fn delayed_attachment_releases_old_bags_but_keeps_reparented_sprites() {
    exercise(true, 100, false);
    exercise(false, 20, false);
}

#[test]
#[ignore = "长程压力回归，中途不强制 GC"]
fn natural_collection_catches_up_with_preview_churn() {
    exercise(true, 1000, true);
}

fn exercise(loaded: bool, rounds: usize, natural: bool) {
    // 进程级影片计数不能与另一播放器同时取样。
    static RUN: Mutex<()> = Mutex::new(());
    let _guard = RUN.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scene::dir();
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
        .with_mobile_gc_pacing(
            natural && std::env::var("MOLE_TEST_MOBILE_GC").as_deref() != Ok("0"),
        )
        .with_frame_rate(natural.then_some(24.0))
        .with_autoplay(true)
        .with_navigator(navigator)
        .with_log(events.clone())
        .build();
    // 模拟原始记录中约 73.7 万个常驻对象。使用多个小根，避免把整批
    // 指针追踪合并为不可切分的一次操作。各组句柄由宿主保留至最终取样。
    let resident = if natural && std::env::var("MOLE_TEST_RESIDENT").as_deref() == Ok("1") {
        use gc_arena::{DynamicRoot, Gc, Rootable, Static};
        type Group = DynamicRoot<Rootable![Vec<Gc<'_, Static<[u8; 72]>>>]>;
        let mut p = player.lock().unwrap();
        let roots: Vec<Group> = p.mutate_with_update_context(|ctx| {
            let mc = ctx.gc();
            (0..2780)
                .map(|_| {
                    let nodes = (0..256)
                        .map(|_| Gc::new(mc, Static([0u8; 72])))
                        .collect::<Vec<_>>();
                    ctx.dynamic_root.stash(mc, Gc::new(mc, nodes))
                })
                .collect()
        });
        p.force_gc();
        eprintln!("常驻对象起点 {:?}", p.gc_stats());
        assert!(p.gc_stats().0 >= 2780 * 256);
        Some(roots)
    } else {
        None
    };
    let mut samples = vec![];
    let mut ticks = Vec::new();
    // 把预热和结尾强制回收排除，只采样自然更新，单列一次更新中所有 GC 调用的合计。
    let mut gc_us = Vec::new();
    if natural {
        player.lock().unwrap().set_gc_timing(true);
    }
    for _ in 0..rounds * 30 {
        {
            let mut p = player.lock().unwrap();
            if p.preload(&mut ExecutionLimit::none()) {
                if natural {
                    let start = std::time::Instant::now();
                    p.tick(ruffle_core::FloatDuration::from_millis(1000.0 / 24.0));
                    ticks.push(start.elapsed().as_micros());
                    let (_, total, _) = p.take_gc_timing().expect("已开启 GC 计时");
                    gc_us.push(total.as_micros());
                } else {
                    p.run_frame();
                }
            }
        }
        executor.run();
        for message in events.0.lock().unwrap().drain(..) {
            let mut p = player.lock().unwrap();
            if !natural {
                p.force_gc();
                p.force_gc();
            }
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
    if natural {
        let mut p = player.lock().unwrap();
        let peak = samples.iter().map(|s| s.1).max().unwrap();
        let bytes = samples.iter().map(|s| s.3).max().unwrap();
        ticks.sort_unstable();
        gc_us.sort_unstable();
        eprintln!(
            "更新峰值 {} 微秒，GC 每次更新 P99 {} 微秒，峰值 {} 微秒，总计 {} 微秒，超 4 毫秒 {} 次",
            ticks.last().unwrap(),
            gc_us[gc_us.len() * 99 / 100],
            gc_us.last().unwrap(),
            gc_us.iter().sum::<u128>(),
            gc_us.iter().filter(|&&us| us > 4000).count()
        );
        p.force_gc();
        p.force_gc();
        let final_count = p.library_movie_count();
        eprintln!(
            "峰值 {peak} 库、{bytes} 字节，结尾回收后 {final_count} 库、{} 字节，{} 次更新 P99 {} 微秒",
            p.gc_stats().1,
            ticks.len(),
            ticks[ticks.len() * 99 / 100]
        );
        assert_eq!(final_count, 7);
        if resident.is_some() {
            assert!(p.gc_stats().0 >= 2780 * 256);
        }
        // 无回收时每轮新增五个库。前后两段都必须观察到自然回收。
        for section in samples.chunks_exact(rounds / 2) {
            assert!(section.windows(2).any(|s| s[1].1 < s[0].1));
        }
        for (i, sample) in samples.iter().enumerate() {
            assert_eq!(sample.0, format!("{} 6 true", i + 1));
        }
        return;
    }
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
