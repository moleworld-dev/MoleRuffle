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
    let mut executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&dir, &executor).unwrap();
    let path = dir.join(name);
    let root = SwfMovie::from_data(
        &std::fs::read(&path).unwrap(),
        url::Url::from_file_path(path).unwrap().to_string(),
        None,
    )
    .unwrap();
    let events = Events::default();
    let player = PlayerBuilder::new()
        .with_scene_library_gc(true)
        .with_loader_unload_events(std::env::var("MOLE_LOADER_UNLOAD").as_deref() != Ok("0"))
        .with_movie(root)
        .with_autoplay(true)
        .with_navigator(navigator)
        .with_log(events.clone())
        .build();
    let mut times = Vec::new();
    for _ in 0..frames {
        let mut p = player.lock().unwrap();
        if p.preload(&mut ExecutionLimit::none()) {
            let now = std::time::Instant::now();
            p.run_frame();
            times.push(now.elapsed().as_micros());
        }
        drop(p);
        executor.run();
    }
    times.sort_unstable();
    eprintln!(
        "帧数 {}，总计 {} 微秒，P95 {} 微秒，最大 {} 微秒",
        times.len(),
        times.iter().sum::<u128>(),
        times[times.len() * 95 / 100],
        times.last().unwrap()
    );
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
