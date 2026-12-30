//! 处理游戏与设置浮层共享的重绘和光标输入。

pub(crate) fn update_frame(game_dirty: bool, update: impl FnOnce() -> bool) -> bool {
    // 浮层有待处理的输入和动作。不能因游戏已经请求重绘就跳过它。
    let overlay_dirty = update();
    game_dirty || overlay_dirty
}

// 只合并末尾相邻的光标事件，不跨越按键、点击或其它输入。
pub(crate) fn coalesce_cursor(raw: &mut egui::RawInput) {
    use egui::Event::{PointerGone, PointerMoved};
    let n = raw.events.len();
    if n >= 2
        && raw.events[n - 2..]
            .iter()
            .all(|e| matches!(e, PointerMoved(_) | PointerGone))
    {
        raw.events.swap_remove(n - 2);
    }
}

pub(crate) fn gear_pointer(
    raw: &egui::RawInput,
    previous: impl FnOnce() -> Option<egui::Pos2>,
) -> Option<egui::Pos2> {
    match raw.events.last() {
        Some(egui::Event::PointerMoved(pos)) => Some(*pos),
        Some(egui::Event::PointerGone) => None,
        _ => previous(),
    }
}

#[cfg(test)]
mod overlay_regression {
    use super::*;

    #[test]
    fn busy_game_processes_panel_input_every_turn() {
        let mut calls = 0;
        for _ in 0..240 {
            assert!(update_frame(true, || {
                calls += 1;
                false
            }));
        }
        assert_eq!(calls, 240);
        assert!(update_frame(false, || true));
        assert!(!update_frame(false, || false));
    }

    #[test]
    fn closed_overlay_keeps_only_latest_move() {
        let mut raw = egui::RawInput::default();
        for x in 0..120_000 {
            raw.events
                .push(egui::Event::PointerMoved(egui::pos2(x as f32, 0.0)));
            coalesce_cursor(&mut raw);
        }
        eprintln!(
            "保留事件 {}，队列容量 {} 字节",
            raw.events.len(),
            raw.events.capacity() * std::mem::size_of::<egui::Event>()
        );
        assert_eq!(raw.events.len(), 1);
        assert_eq!(
            gear_pointer(&raw, || None),
            Some(egui::pos2(119_999.0, 0.0))
        );
    }

    #[test]
    fn gear_uses_new_position_before_another_ui_frame() {
        let mut raw = egui::RawInput::default();
        let inside = egui::pos2(21.0, 21.0);
        let outside = egui::pos2(101.0, 101.0);
        let previous = || Some(outside);
        assert_eq!(gear_pointer(&raw, previous), Some(outside));
        raw.events.push(egui::Event::Copy);
        raw.events.push(egui::Event::PointerMoved(inside));
        coalesce_cursor(&mut raw);
        assert_eq!(gear_pointer(&raw, previous), Some(inside));
        raw.events.push(egui::Event::PointerGone);
        coalesce_cursor(&mut raw);
        assert_eq!(gear_pointer(&raw, previous), None);
        assert!(matches!(raw.events.first(), Some(egui::Event::Copy)));
    }
}
