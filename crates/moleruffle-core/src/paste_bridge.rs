//! UIKit 与播放器都在主线程上同步处理粘贴。待投递的草稿只在本次事件内可读。
use std::cell::RefCell;

#[derive(Default)]
struct Paste {
    pending: Option<String>,
    active: Option<String>,
}

thread_local! {
    static PASTE: RefCell<Paste> = const { RefCell::new(Paste {
        pending: None,
        active: None,
    }) };
}

pub fn deliver(text: String) {
    PASTE.with_borrow_mut(|p| p.pending = Some(text));
}

pub fn clear() {
    PASTE.with_borrow_mut(|p| *p = Paste::default());
}

/// 门控与实际插入可在同一个事件内多次读取。
pub fn peek() -> Option<String> {
    PASTE.with_borrow(|p| p.active.clone())
}

pub fn dispatch(accept: bool, send: impl FnOnce()) -> bool {
    if !accept {
        clear();
        return false;
    }
    let ready = PASTE.with_borrow_mut(|p| {
        if p.active.is_some() {
            return false;
        }
        p.active = p.pending.take();
        p.active.is_some()
    });
    if !ready {
        return false;
    }

    struct Finish;
    impl Drop for Finish {
        fn drop(&mut self) {
            PASTE.with_borrow_mut(|p| p.active = None);
        }
    }
    // 跨脚本回调不持有借用，结束时保留回调中新投递的下一份草稿。
    let _finish = Finish;
    send();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_expires_after_dispatch() {
        clear();
        deliver("临时草稿".into());
        assert!(dispatch(true, || {
            assert_eq!(peek().as_deref(), Some("临时草稿"));
            assert_eq!(peek().as_deref(), Some("临时草稿"));
        }));
        assert_eq!(peek(), None);
        assert!(!dispatch(true, || panic!("重复触发")));
    }

    #[test]
    fn invisible_until_dispatch() {
        clear();
        deliver("临时草稿".into());
        assert_eq!(peek(), None);
        clear();
        assert!(!dispatch(true, || panic!("已失焦")));
    }

    #[test]
    fn hidden_keyboard_drops_late_drafts() {
        clear();
        deliver("迟到的内容".into());
        assert!(!dispatch(false, || panic!("键盘已收起")));
        assert!(!dispatch(true, || panic!("下一次输入不应沿用旧内容")));
    }

    #[test]
    fn new_delivery_during_callback_survives_once() {
        clear();
        deliver("甲".into());
        assert!(dispatch(true, || {
            deliver("乙".into());
            assert!(!dispatch(true, || panic!("重入")));
            assert_eq!(peek().as_deref(), Some("甲"));
        }));
        assert!(dispatch(true, || assert_eq!(peek().as_deref(), Some("乙"))));
        assert_eq!(peek(), None);
    }
}
