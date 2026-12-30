//! 游戏指针使用已换算到渲染视口的像素。原生浮层在进入这里之前处理。
use ruffle_core::{Player, PlayerEvent, events::MouseButton};
use winit::event::TouchPhase;

pub(super) fn move_to(p: &mut Player, x: f64, y: f64) {
    if !p.mouse_in_stage() {
        // 捕获鼠标后，窗口外仍可能有移动事件。只有回到视口内才重新命中。
        let view = p.viewport_dimensions();
        if (0.0..view.width as f64).contains(&x) && (0.0..view.height as f64).contains(&y) {
            p.set_mouse_in_stage(true);
        }
    }
    p.handle_event(PlayerEvent::MouseMove { x, y });
}

pub(super) fn leave(p: &mut Player) {
    // MouseLeave 会按当前位置重新命中。先标记离场，避免抬手后继续悬停。
    // 鼠标拖出窗口时保留按下状态，直到收到真正的 MouseUp。
    p.set_mouse_in_stage(false);
    p.handle_event(PlayerEvent::MouseLeave);
}

pub(super) fn touch(p: &mut Player, phase: TouchPhase, x: f64, y: f64) {
    let button = MouseButton::Left;
    match phase {
        TouchPhase::Started => {
            move_to(p, x, y);
            p.handle_event(PlayerEvent::MouseDown {
                x,
                y,
                button,
                index: None,
            });
        }
        TouchPhase::Moved => move_to(p, x, y),
        TouchPhase::Ended => {
            // 抬手坐标可能已经改变。先完成原控件的点击或拖放，再清除悬停。
            move_to(p, x, y);
            p.handle_event(PlayerEvent::MouseUp { x, y, button });
            leave(p);
        }
        TouchPhase::Cancelled => {
            // 系统接管触摸时在舞台外松开，避免把取消误当成点击。
            let (x, y) = (-10_000., -10_000.);
            p.handle_event(PlayerEvent::MouseMove { x, y });
            p.handle_event(PlayerEvent::MouseUp { x, y, button });
            leave(p);
        }
    }
}

// 游戏只有一个鼠标。手柄和原生工具条先分流，其余手指不能抢走拖动。
#[cfg(any(test, target_os = "ios"))]
#[derive(Default)]
pub(super) struct Contact(Option<u64>);

#[cfg(any(test, target_os = "ios"))]
impl Contact {
    pub fn route(&mut self, id: u64, phase: TouchPhase, toolbar: bool) -> Option<TouchPhase> {
        if phase == TouchPhase::Started {
            if self.0.is_some() || toolbar {
                return None;
            }
            self.0 = Some(id);
        } else if self.0 != Some(id) {
            return None;
        } else if toolbar {
            return self.cancel();
        } else if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.0 = None;
        }
        Some(phase)
    }

    pub fn cancel(&mut self) -> Option<TouchPhase> {
        self.0.take().map(|_| TouchPhase::Cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_core::{
        PlayerBuilder,
        swf::{self, Color, FillStyle, Point, Twips},
        tag_utils::SwfMovie,
    };
    use ruffle_render::shape_utils::DrawCommand;
    use winit::event::TouchPhase::*;

    fn with_button(test: impl FnOnce(&mut Player)) {
        // 在内存中创建按钮，跨帧检查引擎实际悬停、按下状态，无需窗口或网络。
        let mut header = swf::Header::default_with_swf_version(8);
        header.stage_size = swf::Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(960.),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(560.),
        };
        header.num_frames = 1;
        let mut bytes = Vec::new();
        swf::write_swf(&header, &[swf::Tag::ShowFrame], &mut bytes).unwrap();
        let movie = SwfMovie::from_data(&bytes, "file:///button.swf".into(), None).unwrap();
        let player = PlayerBuilder::new()
            .with_viewport_dimensions(960, 560, 1.)
            .with_movie(movie)
            .build();
        let mut p = player.lock().unwrap();
        p.run_frame();
        p.mutate_with_update_context(|c| {
            let button = c.stage.root_clip().unwrap().as_movie_clip().unwrap();
            button.set_forced_button_mode(true);
            let mut d = button.drawing_mut();
            d.set_fill_style(Some(FillStyle::Color(Color::WHITE)));
            d.draw_command(DrawCommand::MoveTo(Point::from_pixels(20., 530.)));
            for (x, y) in [(60., 530.), (60., 560.), (20., 560.), (20., 530.)] {
                d.draw_command(DrawCommand::LineTo(Point::from_pixels(x, y)));
            }
        });
        test(&mut p);
    }

    fn state(p: &mut Player) -> (bool, bool) {
        p.mutate_with_update_context(|c| {
            (
                c.mouse_data.hovered.is_some(),
                c.mouse_data.pressed.is_some(),
            )
        })
    }

    fn send(p: &mut Player, c: &mut Contact, id: u64, phase: TouchPhase, toolbar: bool) {
        if let Some(event) = c.route(id, phase, toolbar) {
            touch(p, event, 40., 559.);
        }
    }

    #[test]
    fn toolbar_releases_game_without_leaking_toolbar_input() {
        with_button(|p| {
            let mut c = Contact::default();
            send(p, &mut c, 1, Started, false);
            assert_eq!(state(p), (true, true));
            send(p, &mut c, 1, Ended, true);
            assert_eq!(state(p), (false, false));
            assert_eq!(c.route(2, Started, true), None);
            assert_eq!(c.route(2, Moved, false), None);
            assert_eq!(c.route(2, Ended, false), None);
        });
    }

    #[test]
    fn second_finger_cannot_release_or_steal_a_drag() {
        with_button(|p| {
            let mut c = Contact::default();
            send(p, &mut c, 1, Started, false);
            send(p, &mut c, 2, Started, false);
            send(p, &mut c, 2, Ended, false);
            assert_eq!(state(p), (true, true));
            assert_eq!(c.route(1, Moved, true), Some(Cancelled));
            assert_eq!(c.route(1, Ended, false), None);
        });
    }

    #[test]
    fn modal_or_suspend_cancels_exactly_once() {
        with_button(|p| {
            let mut c = Contact::default();
            send(p, &mut c, 1, Started, false);
            if let Some(event) = c.cancel() {
                touch(p, event, 40., 559.);
            }
            assert_eq!(state(p), (false, false));
            assert_eq!(c.cancel(), None);
            assert_eq!(c.route(1, Ended, false), None);
            send(p, &mut c, 3, Started, false);
            assert_eq!(state(p), (true, true));
            send(p, &mut c, 3, Ended, false);
            assert_eq!(state(p), (false, false));
        });
    }

    #[test]
    fn repeated_touch_clears_hover_and_reenters() {
        with_button(|p| {
            // Duo 外屏 2034×1398，渲染比例 80%，全宽布局顶部留 43 个舞台单位。
            p.set_viewport_dimensions(ruffle_core::ViewportDimensions {
                width: 1627,
                height: 1118,
                scale_factor: 3.,
            });
            let unit = (2034. / 960.) / 1398.;
            p.set_stage_content_rect(Some([0., 43. * unit, 1., 560. * unit]));
            let (x, y) = (84. * 0.8, 1275. * 0.8);
            for _ in 0..25 {
                touch(p, Started, x, y);
                assert_eq!(state(p), (true, true));
                touch(p, Ended, x, y);
                assert_eq!(state(p), (false, false));
                p.run_frame();
                assert_eq!(state(p), (false, false));
            }
        });
    }

    #[test]
    fn drag_cancel_and_mouse_reentry_preserve_capture() {
        with_button(|p| {
            touch(p, Started, 40., 559.);
            touch(p, Moved, 120., 500.);
            assert_eq!(state(p), (false, true));
            touch(p, Moved, 40., 559.);
            assert_eq!(state(p), (true, true));
            touch(p, Cancelled, 40., 559.);
            assert_eq!(state(p), (false, false));
            move_to(p, 40., 559.);
            let button = MouseButton::Left;
            p.handle_event(PlayerEvent::MouseDown {
                x: 40.,
                y: 559.,
                button,
                index: None,
            });
            leave(p);
            assert_eq!(state(p), (false, true));
            move_to(p, -5., 559.);
            assert!(!p.mouse_in_stage());
            assert_eq!(state(p), (false, true));
            move_to(p, 40., 559.);
            assert_eq!(state(p), (true, true));
            p.handle_event(PlayerEvent::MouseUp {
                x: 40.,
                y: 559.,
                button,
            });
            assert_eq!(state(p), (true, false));
        });
    }
}
