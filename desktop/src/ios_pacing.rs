//! 只安排显示刷新。游戏时钟使用实际流逝时间，由 Player::tick 自己推进。
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_nanos(16_666_667);

#[derive(Default)]
pub(crate) struct DisplayClock {
    next: Option<Instant>,
    cost_us: u64,
}

impl DisplayClock {
    pub(crate) fn observe_render(&mut self, micros: u128) {
        // 最近几次提交的耗时只决定是否补帧。单次长停顿最多按一个显示周期计入。
        let measured = micros.min(INTERVAL.as_micros()) as u64;
        self.cost_us = (self.cost_us * 3 + measured + 2) / 4;
    }

    /// 返回本轮是否需要重绘以及下次唤醒前可等待的时间。
    /// 异步资源和输入会提前唤醒事件循环，不能每次都提交插值帧。
    pub(crate) fn schedule(
        &mut self,
        now: Instant,
        enabled: bool,
        dirty: bool,
        game_wait: Duration,
    ) -> (bool, Duration) {
        if !enabled {
            self.next = None;
            self.cost_us = 0;
            return (dirty, game_wait);
        }
        let due = self.next.unwrap_or(now);
        if now < due {
            return (false, game_wait.min(due - now));
        }
        // 延误整帧或刚回到前台时，丢弃过期显示时刻。避免连续补画。
        let next = if now - due >= INTERVAL {
            now + INTERVAL
        } else {
            due + INTERVAL
        };
        self.next = Some(next);
        // 提交耗时超过半个显示周期时，给下一次逻辑帧留足时间，脏帧照常提交。
        let pressure = Duration::from_micros(self.cost_us) >= INTERVAL / 2;
        let fits = game_wait > Duration::from_micros(self.cost_us);
        (dirty || !pressure || fits, game_wait.min(next - now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_display_is_resampled() {
        let mut clock = DisplayClock::default();
        let t = Instant::now();
        let mut frames = 0;
        for ms in 0..1000 {
            let (draw, wait) = clock.schedule(
                t + Duration::from_millis(ms),
                true,
                ms % 42 == 0,
                Duration::from_millis(5),
            );
            frames += u32::from(draw);
            assert!(wait <= Duration::from_millis(5));
        }
        assert_eq!(frames, 60);
    }

    #[test]
    fn disabled_keeps_dirty_gate_and_timer() {
        let t = Instant::now();
        let mut clock = DisplayClock::default();
        let wait = Duration::from_millis(41);
        for dirty in [true, false] {
            assert_eq!(clock.schedule(t, false, dirty, wait), (dirty, wait));
        }
    }

    #[test]
    fn long_pause_does_not_queue_draws() {
        let t = Instant::now();
        let mut clock = DisplayClock::default();
        let wait = Duration::from_millis(42);
        assert!(clock.schedule(t, true, false, wait).0);
        let later = t + Duration::from_millis(1639);
        assert_eq!(clock.schedule(later, true, false, wait), (true, INTERVAL));
        assert!(!clock.schedule(later, true, false, wait).0);
    }

    #[test]
    fn only_optional_draws_yield_to_game_deadline() {
        let mut clock = DisplayClock::default();
        let t = Instant::now();
        let near = Duration::from_millis(4);
        for _ in 0..12 {
            clock.observe_render(12_000);
        }
        assert_eq!(clock.schedule(t, true, false, near), (false, near));
        assert_eq!(clock.schedule(t + INTERVAL, true, true, near), (true, near));
        assert!(clock.schedule(t + 2 * INTERVAL, true, false, INTERVAL).0);
        for _ in 0..5 {
            clock.observe_render(2000);
        }
        assert!(clock.schedule(t + 3 * INTERVAL, true, false, near).0);
    }

    #[test]
    fn isolated_stall_and_reenable_preserve_cadence() {
        let mut clock = DisplayClock::default();
        let t = Instant::now();
        clock.observe_render(1_640_000);
        assert!(clock.schedule(t, true, false, Duration::ZERO).0);
        for _ in 0..8 {
            clock.observe_render(14_000);
        }
        assert!(!clock.schedule(t + INTERVAL, false, false, Duration::ZERO).0);
        assert!(clock.schedule(t + INTERVAL, true, false, Duration::ZERO).0);
    }
}
