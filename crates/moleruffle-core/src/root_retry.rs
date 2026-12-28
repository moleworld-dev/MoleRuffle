//! 每个播放器各自维护主影片重试。只在收到失败通知后安排一次请求。
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct RootMovieRetry {
    deadline: Option<Instant>,
    failures: u32,
}

impl RootMovieRetry {
    /// 主循环定期调用。返回 true 时发起一次请求，等待它成功或再次通知失败。
    pub fn poll(&mut self, now: Instant, failed: bool) -> bool {
        if failed && self.deadline.is_none() {
            self.failures = self.failures.saturating_add(1);
            let seconds = match self.failures {
                1 => 2,
                2 => 4,
                3 => 8,
                _ => 10,
            };
            tracing::warn!("主 SWF 第 {} 次加载失败，{seconds} 秒后重试", self.failures);
            self.deadline = Some(now + Duration::from_secs(seconds));
        }
        if self.deadline.is_some_and(|at| now >= at) {
            self.deadline = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 断网退避且成功后不再发起请求() {
        let mut retry = RootMovieRetry::default();
        let mut now = Instant::now();
        assert!(!retry.poll(now, false));
        for seconds in [2, 4, 8, 10, 10] {
            assert!(!retry.poll(now, true));
            now += Duration::from_secs(seconds);
            assert!(!retry.poll(now - Duration::from_millis(1), false));
            assert!(retry.poll(now, false));
            assert!(!retry.poll(now, false));
        }
        assert!(!retry.poll(now + Duration::from_secs(3600), false));
    }

    #[test]
    fn 重复失败通知不会推迟或叠加请求() {
        let mut retry = RootMovieRetry::default();
        let start = Instant::now();
        assert!(!retry.poll(start, true));
        assert!(!retry.poll(start + Duration::from_secs(1), true));
        assert!(retry.poll(start + Duration::from_secs(2), false));
        assert!(!retry.poll(start + Duration::from_secs(6), false));
    }
}
