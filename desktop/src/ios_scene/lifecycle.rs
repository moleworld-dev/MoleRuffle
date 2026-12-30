//! UIKit 更新目标场景，事件循环处理暂停和恢复。两次通知之间可能没有事件循环回调。
use std::ops::Deref;

#[derive(PartialEq, Eq)]
enum Phase {
    Inactive,
    Running,
    PausePending,
}

pub(crate) struct Lifecycle<T> {
    scene: Option<T>,
    phase: Phase,
}

impl<T: Deref> Lifecycle<T> {
    pub(crate) const fn new() -> Self {
        Self {
            scene: None,
            phase: Phase::Inactive,
        }
    }

    fn is_current(&self, scene: &T::Target) -> bool {
        self.scene
            .as_deref()
            .is_some_and(|s| std::ptr::eq(s, scene))
    }

    pub(crate) fn activate(&mut self, scene: T) -> bool {
        if self.is_current(&scene) {
            return false;
        }
        self.change(Some(scene));
        true
    }

    pub(crate) fn deactivate(&mut self, scene: &T::Target) -> bool {
        // 旧场景的断开通知可能晚于新场景激活。
        if !self.is_current(scene) {
            return false;
        }
        self.change(None);
        true
    }

    fn change(&mut self, scene: Option<T>) {
        if self.phase == Phase::Running {
            self.phase = Phase::PausePending;
        }
        self.scene = scene;
    }

    pub(crate) fn begin_suspend(&mut self) -> bool {
        if self.phase != Phase::PausePending {
            return false;
        }
        self.phase = Phase::Inactive;
        true
    }

    pub(crate) fn begin_resume(&mut self) -> bool {
        if self.phase != Phase::Inactive || self.scene.is_none() {
            return false;
        }
        self.phase = Phase::Running;
        true
    }

    pub(crate) fn active_scene(&self) -> Option<&T> {
        self.scene.as_ref().filter(|_| self.phase == Phase::Running)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_resume_and_duplicate_notifications() {
        let first = 1;
        let mut state = Lifecycle::new();
        assert!(!state.begin_resume());
        assert!(state.activate(&first));
        assert!(state.begin_resume());
        assert!(!state.activate(&first));
        assert!(!state.begin_resume());
        assert!(state.deactivate(&first));
        assert!(!state.deactivate(&first));
        assert!(state.begin_suspend());
        assert!(!state.begin_suspend());
        assert!(!state.begin_resume());
        assert!(state.activate(&first));
        assert!(state.begin_resume());
    }

    #[test]
    fn delayed_dispatch_reclaims_once_before_reattaching() {
        let first = 1;
        let mut state = Lifecycle::new();
        state.activate(&first);
        assert!(state.begin_resume());
        state.deactivate(&first);
        let second = 2;
        state.activate(&second);
        assert!(state.active_scene().is_none());
        assert!(!state.begin_resume());
        let mut cleanups = 0;
        let mut attachments = Vec::new();
        for _ in 0..2 {
            if state.begin_suspend() {
                cleanups += 1;
            }
            if state.begin_resume() {
                attachments.push(**state.active_scene().unwrap());
            }
        }
        assert_eq!((attachments, cleanups), (vec![2], 1));
    }

    #[test]
    fn late_disconnect_does_not_remove_replacement() {
        let first = 1;
        let mut state = Lifecycle::new();
        state.activate(&first);
        assert!(state.begin_resume());
        let second = 2;
        state.activate(&second);
        assert!(!state.deactivate(&first));
        assert!(state.begin_suspend());
        assert!(state.begin_resume());
        assert_eq!(state.active_scene(), Some(&&second));
    }

    #[test]
    fn fast_return_to_same_scene_keeps_pending_pause() {
        let scene = 1;
        let mut state = Lifecycle::new();
        state.activate(&scene);
        assert!(state.begin_resume());
        state.deactivate(&scene);
        state.activate(&scene);
        assert!(!state.begin_resume());
        assert!(state.begin_suspend());
        assert!(state.begin_resume());
        assert!(!state.begin_suspend());
    }

    #[test]
    fn never_attached_scene_needs_no_cleanup() {
        let first = 1;
        let mut state = Lifecycle::new();
        state.activate(&first);
        state.deactivate(&first);
        assert!(!state.begin_suspend());
        assert!(!state.begin_resume());
    }
}
