//! 原生提示只在前台轮询，弱连接状态不触发自动重登。
use moleruffle_core::{self as mole, session::SessionGuard};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use ruffle_core::Player;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::window::Window;

unsafe extern "C" {
    fn mole_disconnect_present(view: *mut c_void);
    fn mole_disconnect_poll(view: *mut c_void) -> i32;
    fn mole_disconnect_cancel(view: *mut c_void);
}

pub(super) struct Watch {
    guard: SessionGuard,
    next: Instant,
    prompted: bool,
    enabled: bool,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            guard: SessionGuard::default(),
            next: Instant::now(),
            prompted: false,
            enabled: mole::server::selected().id == mole::server::OFFICIAL.id
                && std::env::var("MOLE_DISCONNECT_UI").as_deref() != Ok("0"),
        }
    }
}

impl Watch {
    pub(super) fn requested(&mut self, window: &Window, player: &Arc<Mutex<Player>>) -> bool {
        let now = Instant::now();
        if !self.enabled || now < self.next {
            return false;
        }
        self.next = now + Duration::from_millis(250);
        let Ok(handle) = window.window_handle() else {
            return false;
        };
        let RawWindowHandle::UiKit(kit) = handle.as_raw() else {
            return false;
        };
        let view = kit.ui_view.as_ptr();
        // 在 UIKit 调用前释放播放器锁，避免弹窗产生的视图回调重入。
        let ((world, connected), bag) = {
            let p = player.lock().expect("player lock");
            let state = p.mole_session_state();
            (state, state.0 && !state.1 && p.mole_inventory_visible())
        };
        // SAFETY: 在主线程使用 winit 当前持有的 UIView。重连优先于迟到的点击。
        unsafe {
            if !self.guard.observe(now, world, connected, bag) {
                if self.prompted {
                    mole_disconnect_cancel(view);
                    self.prompted = false;
                }
                return false;
            }
            match mole_disconnect_poll(view) {
                1 => return true,
                2 => {
                    self.guard.dismiss();
                    self.prompted = false;
                }
                _ => {
                    mole_disconnect_present(view);
                    self.prompted = true;
                }
            }
        }
        false
    }
}
