//! 模拟器诊断。只记录相邻两次渲染返回间的互斥区间，不能代表显示器呈现时间。
use std::time::{Duration, Instant};

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Sample {
    pub interval: Duration,
    pub tasks: Duration,
    pub longest_task: Duration,
    pub task_count: u32,
    pub logic: Duration,
    pub host: Duration,
    pub render: Duration,
    pub other: Duration,
}

#[derive(Default)]
pub(crate) struct FrameGap {
    previous: Option<Instant>,
    pending: Sample,
}

impl FrameGap {
    pub fn task(&mut self, duration: Duration) {
        self.pending.task_count += 1;
        self.pending.tasks += duration;
        self.pending.longest_task = self.pending.longest_task.max(duration);
    }

    pub fn update(&mut self, duration: Duration, logic: Duration) {
        self.pending.logic += logic;
        self.pending.host += duration.saturating_sub(logic);
    }

    pub fn submit(&mut self, now: Instant, render: Duration) -> Option<Sample> {
        let mut sample = std::mem::take(&mut self.pending);
        let from = self.previous.replace(now)?;
        sample.interval = now.saturating_duration_since(from);
        if sample.interval < Duration::from_millis(100) {
            return None;
        }
        sample.render = render;
        sample.other = sample
            .interval
            .saturating_sub(sample.tasks + sample.logic + sample.host + sample.render);
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn us(n: u64) -> Duration {
        Duration::from_micros(n)
    }

    #[test]
    fn same_gap_can_be_work_or_wait() {
        for work in [false, true] {
            let mut gap = FrameGap::default();
            let start = Instant::now();
            assert!(gap.submit(start, ms(2)).is_none());
            if work {
                gap.task(ms(210));
                gap.task(us(16_340));
            }
            gap.update(us(10_220), us(10_220));
            let s = gap.submit(start + us(241_500), us(4_940)).unwrap();
            assert_eq!(s.other, if work { ms(0) } else { us(226_340) });
            assert_eq!(s.longest_task, if work { ms(210) } else { ms(0) });
            assert_eq!(s.task_count, if work { 2 } else { 0 });
        }
    }

    #[test]
    fn updates_add_up_without_double_counting() {
        let mut gap = FrameGap::default();
        let start = Instant::now();
        gap.submit(start, ms(0));
        gap.update(ms(50), ms(40));
        gap.update(ms(70), ms(50));
        gap.task(ms(1500));
        let s = gap.submit(start + ms(1640), ms(20)).unwrap();
        assert_eq!((s.logic, s.host, s.other), (ms(90), ms(30), ms(0)));
        assert_eq!(s.tasks, ms(1500));
    }

    #[test]
    fn fast_or_suspended_intervals_do_not_contaminate_the_next_sample() {
        let mut gap = FrameGap::default();
        let start = Instant::now();
        gap.submit(start, ms(1));
        gap.task(ms(40));
        assert!(gap.submit(start + ms(99), ms(1)).is_none());
        let next = gap.submit(start + ms(199), ms(10)).unwrap();
        assert_eq!(next.other, ms(90));
        gap = FrameGap::default();
        gap.task(ms(500));
        assert!(gap.submit(start + ms(5000), ms(1)).is_none());
        assert_eq!(gap.submit(start + ms(5200), ms(5)).unwrap().other, ms(195));
    }
}
