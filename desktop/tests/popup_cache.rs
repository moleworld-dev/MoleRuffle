//! 离屏 GPU 回归。无需账号、音频或网络，独立进程读取缓存目标计数。
use ruffle_core::{PlayerBuilder, limits::ExecutionLimit, tag_utils::SwfMovie};
use ruffle_render::{evict, quality::StageQuality};
use ruffle_render_wgpu::{backend::WgpuRenderBackend, target::TextureTarget};
use std::{any::Any, sync::atomic::Ordering::Relaxed};

#[test]
#[ignore = "需要支持 wgpu 的图形设备"]
fn retained_popup_releases_only_detached_textures() {
    let renderer =
        WgpuRenderBackend::for_offscreen((64, 64), wgpu::Backends::PRIMARY, Default::default())
            .unwrap();
    let reuse = std::env::var("MOLE_EMPTY_REUSE").as_deref() != Ok("0");
    evict::set_fast_paths(reuse);
    evict::set_cab_memo(true);
    evict::set_blend_defer(true);
    evict::set_blend_bounds(true);
    let movie = SwfMovie::from_data(
        include_bytes!("scene/PopupCache.swf"),
        "file:///PopupCache.swf".into(),
        None,
    )
    .unwrap();
    let player = PlayerBuilder::new()
        .with_movie(movie)
        .with_detached_cache_gc(std::env::var("MOLE_IDLE_CAB").as_deref() != Ok("0"))
        .with_cache_gc(true)
        .with_renderer(renderer)
        .with_viewport_dimensions(64, 64, 1.0)
        .with_quality(StageQuality::High8x8)
        .with_autoplay(true)
        .build();
    let mut p = player.lock().unwrap();
    assert!(p.preload(&mut ExecutionLimit::none()));
    let pressure = std::env::var("MOLE_TEST_PRESSURE").as_deref() == Ok("1");
    let mut peak = 0;
    let mut closed = 0;
    for i in 0..56 {
        p.run_frame();
        p.render();
        let image = (p.renderer() as &dyn Any)
            .downcast_ref::<WgpuRenderBackend<TextureTarget>>()
            .unwrap()
            .capture_frame()
            .unwrap();
        let live = evict::EMPTY_LIVE_BYTES.load(Relaxed);
        peak = peak.max(live);
        if i == 46 {
            p.force_gc();
            closed = evict::EMPTY_LIVE_BYTES.load(Relaxed);
        }
        if pressure && matches!(i, 22 | 46) {
            let renderer = (p.renderer_mut() as &mut dyn Any)
                .downcast_mut::<WgpuRenderBackend<TextureTarget>>()
                .unwrap();
            let before = renderer.retained_cache_bytes();
            renderer.release_render_caches();
            assert_eq!(renderer.retained_cache_bytes(), [0; 4]);
            renderer.release_render_caches();
            let after = evict::GPU_GAUGES.each_ref().map(|item| item.load(Relaxed));
            eprintln!("pressure frame={i} before={before:?} after={after:?}");
            assert!(before.iter().sum::<u64>() > 0);
            assert_eq!(after, [0; 4]);
            assert_eq!(
                evict::EMPTY_LIVE_BYTES.load(Relaxed),
                if i == 46 { closed } else { live }
            );
        }
        for (x, y, pixel) in image.enumerate_pixels() {
            let expected = if x >= 56 && y < 8 {
                [0, 0, 255, 255]
            } else if x < 48 && y < 48 && ((1..=40).contains(&i) || (49..=50).contains(&i)) {
                if i % 2 == 1 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 255]
                }
            } else {
                [255; 4]
            };
            assert_eq!(pixel.0, expected, "frame {i}, ({x}, {y})");
        }
    }
    let stats = evict::EMPTY_REUSE_STATS.each_ref().map(|v| v.load(Relaxed));
    eprintln!("peak={peak} closed={closed} pool={stats:?}");
    assert_eq!(closed, 8 * 8 * 4);
    assert!(peak <= 2 * 48 * 48 * 4 + 8 * 8 * 4);
    if reuse && !pressure {
        assert_eq!(stats[1], 3);
        assert_eq!(stats[0], 40);
    }
}
