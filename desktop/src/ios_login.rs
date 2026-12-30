//! 官服登录时使用 UIKit 的密码自动填充。无剪贴板中转、无自动提交。
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use winit::window::Window;

unsafe extern "C" {
    fn mole_login_show(view: *mut c_void, account: *const c_char, password: bool) -> bool;
    fn mole_login_action(
        view: *mut c_void,
        account: *mut *const c_char,
        password: *mut *const c_char,
    ) -> i32;
    fn mole_login_end(view: *mut c_void, retry: bool, submitted: bool) -> bool;
    fn mole_prefill_enabled() -> bool;
    fn mole_set_prefill(enabled: bool);
    fn mole_has_saved() -> bool;
    fn mole_forget_saved() -> bool;
}

fn view(window: &Window) -> Option<*mut c_void> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::UiKit(h) => Some(h.ui_view.as_ptr()),
        _ => None,
    }
}

pub fn open(window: &Window, account: String, password: bool) -> bool {
    let (Some(v), Ok(account)) = (view(window), CString::new(account)) else {
        return false;
    };
    // SAFETY: winit 在 UIKit 主线程上持有视图，账号由 UIKit 同步复制。
    unsafe { mole_login_show(v, account.as_ptr(), password) }
}

pub fn poll(
    window: &Window,
    keyboard: &AtomicBool,
    finish: impl FnOnce(Option<(&str, &str)>) -> bool,
) -> bool {
    let Some(v) = view(window) else { return false };
    let focused = keyboard.load(Ordering::Relaxed);
    let (mut account, mut password) = (std::ptr::null(), std::ptr::null());
    // SAFETY: 只在主线程的当前自动释放池里读取，先复制再允许脚本回调或销毁表单。
    unsafe {
        let action = if focused {
            mole_login_action(v, &mut account, &mut password)
        } else {
            -1
        };
        let retry = match action {
            0 => return true,
            1 if !account.is_null() && !password.is_null() => {
                let a = CStr::from_ptr(account).to_string_lossy().into_owned();
                let b = CStr::from_ptr(password).to_string_lossy().into_owned();
                !finish(Some((&a, &b)))
            }
            _ => {
                if focused {
                    finish(None);
                    // 影片可能已隐藏或移除登录框，导致取消回调无法重置焦点。
                    // 消费本次请求，避免同一轮又打开游戏键盘。再次点输入框会重新请求。
                    keyboard.store(false, Ordering::Relaxed);
                }
                false
            }
        };
        mole_login_end(v, retry, action == 1 && !retry)
    }
}

pub fn saved() -> bool {
    unsafe { mole_has_saved() }
}
pub fn forget() -> bool {
    unsafe { mole_forget_saved() }
}

pub fn prefill() -> bool {
    unsafe { mole_prefill_enabled() }
}
pub fn set_prefill(enabled: bool) {
    unsafe { mole_set_prefill(enabled) }
}
