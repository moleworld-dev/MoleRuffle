//! 仅在确实进入游戏后观察连接。隐藏舞台、切图和挂起期间的时间不计入持续断开。
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_secs(3);
const MAX_SAMPLE_GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct SessionGuard {
    entered: bool,
    missing_since: Option<Instant>,
    previous: Option<Instant>,
    dismissed: bool,
    inventory: bool,
}

impl SessionGuard {
    /// 客户端在前台每约 250 毫秒采样。返回值表示应保持一份可取消的断线提示。
    pub fn observe(&mut self, now: Instant, world: bool, connected: bool, inventory: bool) -> bool {
        if self.previous.replace(now).is_some_and(|last| {
            now.checked_duration_since(last)
                .is_none_or(|gap| gap > MAX_SAMPLE_GAP)
        }) {
            self.missing_since = None;
        }
        if connected {
            self.entered |= world;
            self.dismissed = false;
        }
        if !self.entered || !world || connected {
            self.missing_since = None;
            self.inventory = inventory;
            return false;
        }
        if inventory && !self.inventory {
            self.dismissed = false;
        }
        self.inventory = inventory;
        let start = *self.missing_since.get_or_insert(now);
        !self.dismissed && now.saturating_duration_since(start) >= GRACE
    }

    /// 暂时关闭只作用于这次断线，不重复打扰。再次进入背包时允许重新提示。
    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks() -> impl FnMut() -> Instant {
        let mut now = Instant::now();
        move || {
            now += Duration::from_millis(250);
            now
        }
    }

    #[test]
    fn login_or_loading_alone_is_not_a_session() {
        let mut guard = SessionGuard::default();
        let mut now = ticks();
        for (world, connected) in [(false, true), (true, false), (false, false)] {
            for _ in 0..30 {
                assert!(!guard.observe(now(), world, connected, false));
            }
        }
    }

    #[test]
    fn wait_for_continuous_loss_and_hide_on_recovery() {
        let mut guard = SessionGuard::default();
        let mut now = ticks();
        for _ in 0..2 {
            assert!(!guard.observe(now(), true, true, false));
            for _ in 0..12 {
                assert!(!guard.observe(now(), true, false, false));
            }
            assert!(guard.observe(now(), true, false, false));
        }
    }

    #[test]
    fn no_popup_loop_until_reopening_inventory() {
        let mut guard = SessionGuard::default();
        let mut now = ticks();
        guard.observe(now(), true, true, false);
        for _ in 0..12 {
            guard.observe(now(), true, false, true);
        }
        assert!(guard.observe(now(), true, false, true));
        guard.dismiss();
        for _ in 0..60 {
            assert!(!guard.observe(now(), true, false, true));
        }
        assert!(!guard.observe(now(), true, false, false));
        assert!(guard.observe(now(), true, false, true));
        guard.dismiss();
        assert!(!guard.observe(now(), true, true, false));
        for _ in 0..12 {
            assert!(!guard.observe(now(), true, false, false));
        }
        assert!(guard.observe(now(), true, false, false));
    }

    #[test]
    fn background_time_and_missing_world_do_not_count() {
        let mut guard = SessionGuard::default();
        let mut now = ticks();
        guard.observe(now(), true, true, false);
        for _ in 0..12 {
            assert!(!guard.observe(now(), true, false, false));
        }
        assert!(!guard.observe(now(), false, false, false));
        for _ in 0..12 {
            assert!(!guard.observe(now(), true, false, false));
        }
        for _ in 0..200 {
            now();
        }
        assert!(!guard.observe(now(), true, false, false));
        assert!(!guard.observe(now(), true, true, false));
    }
}
