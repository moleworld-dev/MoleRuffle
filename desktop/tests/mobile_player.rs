use ruffle_core::PlayerBuilder;
use ruffle_core::backend::{
    log::LogBackend,
    navigator::{NullExecutor, NullNavigatorBackend},
};
use ruffle_core::limits::ExecutionLimit;
use ruffle_core::tag_utils::SwfMovie;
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
    play_from(name, frames, &dir)
}

fn play_from(name: &str, frames: usize, dir: &Path) -> Vec<String> {
    let mut executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(dir, &executor).unwrap();
    let path = dir.join(name);
    let root = SwfMovie::from_data(
        &std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scene").join(name))
            .unwrap(),
        url::Url::from_file_path(path).unwrap().to_string(),
        None,
    )
    .unwrap();
    let events = Events::default();
    let player = PlayerBuilder::new()
        .with_scene_library_gc(true)
        .with_mole_scene_lifetime(matches!(
            name,
            "ReplaceViews.swf" | "Task.swf" | "PeopleManageView.swf"
        ))
        .with_mole_tail_lifetime(std::env::var("MOLE_TAIL_LIFETIME").as_deref() != Ok("0"))
        .with_mole_task_lifetime(std::env::var("MOLE_TASK_LIFETIME").as_deref() != Ok("0"))
        .with_mole_panel_lifetime(std::env::var("MOLE_PANEL_LIFETIME").as_deref() != Ok("0"))
        .with_deferred_script_goto(std::env::var("MOLE_DEFER_GOTO").as_deref() != Ok("0"))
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
    if name == "PanelFrames.swf" {
        let mut steady = times[4..25].to_vec();
        steady.sort_unstable();
        eprintln!("76 次跳帧中位 {} 微秒，P95 {} 微秒", steady[10], steady[19]);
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
                p.gc_stats()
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
    assert_eq!(
        play("RowCopy.swf", 82),
        [
            "ff00ff00 800000ff ffffffff ffff0000",
            "ff00ff00 ff7f0080 ffffffff ffff0000",
            "ff00ff00 ff0000fe ffffffff ffff0000",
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

#[test]
fn panel_gotos_keep_constructed_and_exit_events() {
    assert_eq!(play("PanelFrames.swf", 26), ["complete 24 24"]);
}

#[test]
fn nested_goto_waits_for_running_script() {
    assert_eq!(play("NestedGoto.swf", 5), ["during=2", "after=1"]);
}

#[test]
fn replacing_views_keeps_current_and_unrelated_callbacks() {
    assert_eq!(
        play("ReplaceViews.swf", 60),
        ["keys=2 other=true current=true", "identyCredit", "other", "doTask550"]
    );
}

#[test]
fn repeated_task_xml_keeps_progress_and_distinct_batches() {
    assert_eq!(
        play("Task.swf", 4),
        [
            "same=2 current=true progress=7 runs=13",
            "changed=4",
            "different=4",
            "replaced=4",
            "binary=2 positions=1,2",
            "mutated=4"
        ]
    );
}

#[test]
fn replaced_character_buttons_preserve_live_and_unrelated_callbacks() {
    assert_eq!(
        play("PeopleManageView.swf", 4),
        [
            "detached=3,3",
            "retired=4,4",
            "current=3,3",
            "attached=6",
            "stillAttached=10",
            "removedLater=11,9"
        ]
    );
}

// The game asset stays outside the repository. The test navigates only to
// a local file, with no account, network, or persistent game state.
#[test]
#[ignore = "set MOLE_DEFEND_DIR to a local directory containing the official defend.swf"]
fn official_detached_npc_delivers_first_frame_event() {
    let dir = std::env::var_os("MOLE_DEFEND_DIR").expect("缺少 MOLE_DEFEND_DIR");
    let dir = std::fs::canonicalize(dir).unwrap();
    assert!(dir.join("defend.swf").is_file());
    assert_eq!(
        play_from("DefendProbe.swf", 48, &dir),
        ["detached=true owner=true", "moleBone"]
    );
}
