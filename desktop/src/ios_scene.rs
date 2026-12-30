//! 单窗口 UIScene 生命周期。UIKit 回调只更新主线程状态并唤醒 winit，
//! 不在回调内重入 App 或创建 Metal 表面。
mod lifecycle;
use self::lifecycle::Lifecycle;
use super::UserEvent;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{ClassType, DeclaredClass, declare_class, mutability};
use objc2_ui_kit::{
    UICoordinateSpace, UIScene, UISceneDelegate, UIView, UIWindowScene, UIWindowSceneDelegate,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{OnceCell, RefCell};
use winit::{event_loop::EventLoopProxy, window::Window};

thread_local! {
    static PROXY: OnceCell<EventLoopProxy<UserEvent>> = const { OnceCell::new() };
    static STATE: RefCell<Lifecycle<Retained<UIScene>>> = const { RefCell::new(Lifecycle::new()) };
}

pub fn register(proxy: EventLoopProxy<UserEvent>) {
    // Info.plist 通过类名查找代理，必须在 UIApplicationMain 之前注册。
    let _ = MoleSceneDelegate::class();
    PROXY.with(|slot| {
        let _ = slot.set(proxy);
    });
}

fn notify() {
    PROXY.with(|slot| {
        if let Some(proxy) = slot.get() {
            let _ = proxy.send_event(UserEvent::SceneChanged);
        }
    });
}

#[cfg(target_abi = "sim")]
unsafe extern "C" {
    fn mole_sim_watch(foreground: bool);
}

fn deactivate(scene: &UIScene) {
    if STATE.with_borrow_mut(|state| state.deactivate(scene)) {
        #[cfg(target_abi = "sim")]
        // SAFETY: UIKit 主线程传入前后台状态，监视器不保留任何界面指针。
        unsafe { mole_sim_watch(false) };
        notify();
    }
}

declare_class!(
    struct MoleSceneDelegate;
    unsafe impl ClassType for MoleSceneDelegate {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "MoleSceneDelegate";
    }
    impl DeclaredClass for MoleSceneDelegate {}
    unsafe impl NSObjectProtocol for MoleSceneDelegate {}
    unsafe impl UISceneDelegate for MoleSceneDelegate {
        #[method(sceneDidBecomeActive:)]
        fn active(&self, scene: &UIScene) {
            if scene.isKindOfClass(UIWindowScene::class())
                && STATE.with_borrow_mut(|state| state.activate(scene.retain()))
            {
                #[cfg(target_abi = "sim")]
                // SAFETY: 只有新的前台窗口场景才开始一轮监视。
                unsafe { mole_sim_watch(true) };
                notify();
            }
        }

        #[method(sceneWillResignActive:)]
        fn resign(&self, scene: &UIScene) {
            deactivate(scene);
        }

        #[method(sceneDidDisconnect:)]
        fn disconnect(&self, scene: &UIScene) {
            deactivate(scene);
        }
    }
    unsafe impl UIWindowSceneDelegate for MoleSceneDelegate {}
);

pub fn active() -> bool {
    STATE.with_borrow(|state| state.active_scene().is_some())
}

pub fn begin_suspend() -> bool {
    STATE.with_borrow_mut(Lifecycle::begin_suspend)
}

pub fn begin_resume() -> bool {
    STATE.with_borrow_mut(Lifecycle::begin_resume)
}

// UIStatusBarHidden 只决定启动状态。场景重新挂载或内外屏切换后，
// 让当前窗口的控制器重新向 UIKit 声明全屏偏好。
pub fn refresh_system_bars(window: &Window) {
    use winit::platform::ios::WindowExtIOS;
    window.set_prefers_status_bar_hidden(true);
    window.set_prefers_home_indicator_hidden(true);
}

pub fn attach(window: &Window) -> Option<()> {
    let scene = STATE.with_borrow(|state| state.active_scene().cloned())?;
    // SAFETY: sceneDidBecomeActive: 只保存已检查过类型的 UIWindowScene。
    let scene: Retained<UIWindowScene> = unsafe { Retained::cast(scene) };
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::UiKit(h) = handle.as_raw() else {
        return None;
    };
    // SAFETY: winit 在窗口存活期间提供有效的 UIView。仅在主线程操作所属的 UIWindow。
    let view = unsafe { &*h.ui_view.as_ptr().cast::<UIView>() };
    let native = view.window()?;
    unsafe {
        native.setWindowScene(Some(&scene));
        native.setFrame(scene.coordinateSpace().bounds());
    }
    native.makeKeyAndVisible();
    refresh_system_bars(window);
    tracing::info!("iOS 窗口已挂到场景 {:?}", native.bounds());
    Some(())
}
