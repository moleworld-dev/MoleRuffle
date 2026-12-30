//! 直接运行登录轮询逻辑。只模拟窗口句柄和原生动作，不调用 UIKit 或钥匙串。
extern crate self as raw_window_handle;
extern crate self as winit;

use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

#[allow(dead_code)]
#[path = "../../desktop/src/ios_login.rs"]
mod ios_login;

pub mod window {
    use super::*;
    #[derive(Default)]
    pub struct Window {
        pub action: i32,
        pub ended: Cell<Option<(bool, bool)>>,
    }
}
use window::Window;

pub struct UiKitHandle {
    pub ui_view: NonNull<c_void>,
}
pub enum RawWindowHandle {
    UiKit(UiKitHandle),
    Other,
}
pub trait HasWindowHandle {
    fn window_handle(&self) -> Result<&Self, ()>;
}
impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<&Self, ()> {
        Ok(self)
    }
}
impl Window {
    fn as_raw(&self) -> RawWindowHandle {
        RawWindowHandle::UiKit(UiKitHandle {
            ui_view: NonNull::from(self).cast(),
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mole_login_action(
    view: *mut c_void,
    user: *mut *const c_char,
    password: *mut *const c_char,
) -> i32 {
    unsafe {
        *user = c"".as_ptr();
        *password = c"".as_ptr();
        (*view.cast::<Window>()).action
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mole_login_end(view: *mut c_void, retry: bool, submitted: bool) -> bool {
    unsafe { (*view.cast::<Window>()).ended.set(Some((retry, submitted))) }
    retry
}

#[test]
fn cancel_after_form_disappears_does_not_open_game_keyboard() {
    let window = Window {
        action: -1,
        ..Default::default()
    };
    let kbd = AtomicBool::new(true);
    let mut canceled = false;
    let native_login = ios_login::poll(&window, &kbd, |input| {
        canceled = input.is_none();
        // 影片已隐藏该表单，mole_login_finish 在重置焦点前返回 false。
        false
    });
    assert!(canceled && !native_login);
    assert_eq!(window.ended.get(), Some((false, false)));
    let want = kbd.load(Ordering::Relaxed) && !native_login;
    assert!(!want, "取消后不应重新打开游戏软键盘");
}

#[test]
fn lost_focus_discards_pending_submit() {
    let window = Window {
        action: 1,
        ..Default::default()
    };
    let kbd = AtomicBool::new(false);
    assert!(!ios_login::poll(&window, &kbd, |_| panic!()));
    assert_eq!(window.ended.get(), Some((false, false)));
}

#[test]
fn idle_after_resume_preserves_open_form() {
    let window = Window::default();
    let kbd = AtomicBool::new(true);
    assert!(ios_login::poll(&window, &kbd, |_| panic!()));
    assert_eq!(window.ended.get(), None);
    assert!(kbd.load(Ordering::Relaxed));
}

#[test]
fn invalid_input_can_be_corrected() {
    let window = Window {
        action: 1,
        ..Default::default()
    };
    let kbd = AtomicBool::new(true);
    assert!(ios_login::poll(&window, &kbd, |input| {
        assert!(input.is_some());
        false
    }));
    assert_eq!(window.ended.get(), Some((true, false)));
    assert!(kbd.load(Ordering::Relaxed));
}
