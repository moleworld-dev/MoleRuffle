//! 只合并官服背包对同一装扮图标短时间内反复输出的脚本跟踪。
//! 不改变脚本收到的加载事件，警告通道和其它类型的错误原样转交。
use crate::cache::EmptyIcons;
use ruffle_core::backend::log::LogBackend;
use std::{cell::RefCell, time::Instant};
use url::Url;

const PREFIX: &str =
    "[object BagViewPanel]物品ico找不到:Error #2124: Loaded file is an unknown type. URL: ";

pub fn game_log<L: LogBackend>(inner: L) -> impl LogBackend {
    GameLog {
        inner,
        last: RefCell::default(),
    }
}

struct GameLog<L> {
    inner: L,
    last: RefCell<Option<(String, Instant)>>,
}

impl<L: LogBackend> GameLog<L> {
    fn trace_at(&self, message: &str, now: Instant) {
        // 最多保留一个通过白名单的短网址。无关跟踪不解析网址。
        if let Some(raw) = message.strip_prefix(PREFIX)
            && raw.len() <= 96
            && let Ok(url) = Url::parse(raw)
            && url.as_str() == raw
            && EmptyIcons::accepts(&url)
        {
            let mut last = self.last.borrow_mut();
            if last.as_ref().is_some_and(|(key, at)| {
                key == raw && now.saturating_duration_since(*at) < EmptyIcons::TTL
            }) {
                return;
            }
            *last = Some((raw.to_owned(), now));
        }
        self.inner.avm_trace(message);
    }
}

impl<L: LogBackend> LogBackend for GameLog<L> {
    fn avm_trace(&self, message: &str) {
        if message.starts_with(PREFIX) {
            self.trace_at(message, Instant::now());
        } else {
            self.inner.avm_trace(message);
        }
    }

    fn avm_warning(&self, message: &str) {
        self.inner.avm_warning(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, time::Duration};

    #[derive(Default)]
    struct Count {
        trace: Cell<u32>,
        warn: Cell<u32>,
    }
    impl LogBackend for Count {
        fn avm_trace(&self, _: &str) {
            self.trace.set(self.trace.get() + 1);
        }
        fn avm_warning(&self, _: &str) {
            self.warn.set(self.warn.get() + 1);
        }
    }

    const ICON: &str = "http://mole.61.com/resource/cloth/icon/18110.swf?i0000001";

    #[test]
    fn replay_and_version_change() {
        let log = GameLog {
            inner: Count::default(),
            last: RefCell::default(),
        };
        let start = Instant::now();
        for ms in [0, 664580, 735510, 806300, 882670, 1065330, 1137160, 1175750] {
            log.trace_at(
                &format!("{PREFIX}{ICON}"),
                start + Duration::from_millis(ms),
            );
        }
        assert_eq!(log.inner.trace.get(), 5);
        let at = start + Duration::from_secs(1176);
        let next = format!("{PREFIX}{ICON}a");
        log.trace_at(&next, at);
        log.trace_at(&next, at + Duration::from_secs(89));
        log.trace_at(&next, at + Duration::from_secs(90));
        assert_eq!(log.inner.trace.get(), 7);
    }

    #[test]
    fn warnings_unrelated_traces_and_other_hosts_pass_through() {
        let log = GameLog {
            inner: Count::default(),
            last: RefCell::default(),
        };
        let msg = format!("{PREFIX}{ICON}");
        for _ in 0..2 {
            log.avm_warning(&msg);
            log.avm_trace(&msg);
            log.avm_trace(&msg.replace("2124", "1009"));
            log.avm_trace(&msg.replace("mole.61.com", "example.net"));
            log.avm_trace(&format!("{msg}&other=1"));
            log.avm_trace("unrelated");
        }
        assert_eq!((log.inner.trace.get(), log.inner.warn.get()), (9, 2));
    }
}
