//! 巡检窗口是固定 UTC+8 时间轴上的半开区间。预览和维护共用同一个选时函数。
//! 每个账号只从实际值班时间中抽样，不依赖任务执行顺序、维护次数或进程内状态。
use crate::{
    model::Method,
    policy::{Config, HOUR, InspectionMode, Plan},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const OFFSET: i64 = 8 * HOUR;
const MARGIN: i64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window {
    pub start: i64,
    pub end: i64,
}

impl Window {
    pub fn at(time: i64, hours: u8) -> Self {
        let width = i64::from(hours) * HOUR;
        let start = (time + OFFSET).div_euclid(width) * width - OFFSET;
        Self {
            start,
            end: start + width,
        }
    }
    pub fn method(self, config: &Config, index: usize) -> Method {
        let n = config.methods.len();
        let pos = if config.inspection_mode == InspectionMode::Global {
            (self.start + OFFSET)
                .div_euclid(self.end - self.start)
                .rem_euclid(n as i64) as usize
        } else {
            index % n
        };
        config.methods[pos]
    }
}

// 最近的手动/加测只推迟冷却，不能覆盖已占用的自动名额。
#[derive(Default, Clone, Copy, Debug)]
pub struct Timing {
    pub ready: i64,
    pub automatic: i64,
}

pub struct Calendar {
    off: BTreeMap<String, Vec<[i64; 2]>>,
}
impl Calendar {
    pub fn new(plan: &Plan, start: i64, end: i64) -> Self {
        Self {
            off: if plan.config.rotation {
                plan.breaks(start, end)
            } else {
                BTreeMap::new()
            },
        }
    }
    pub(super) fn breaks(&self, id: &str) -> &[[i64; 2]] {
        self.off.get(id).map_or(&[], Vec::as_slice)
    }
    pub fn schedule(&self, plan: &Plan, id: &str, w: Window, state: Timing) -> Option<i64> {
        if state.automatic >= w.start {
            return None;
        }
        let off = self.breaks(id);
        let since = plan.rows.get(id)?.since;
        self.pick(id, w, off, since, state.ready)
    }

    // 原计划点已经过去时，等待本窗内下一次可调度时机。
    pub(super) fn after(&self, id: &str, w: Window, mut at: i64) -> Option<i64> {
        for &[a, b] in self.breaks(id) {
            if a <= at && at < b {
                at = b;
            }
        }
        (at < w.end).then_some(at)
    }

    // 按每段长度分配概率，给宿主维护留出余量。短暂值班优先用段首。
    fn pick(&self, id: &str, w: Window, off: &[[i64; 2]], since: i64, ready: i64) -> Option<i64> {
        let hourly = w.end - w.start == HOUR;
        let mut begin = since.max(w.start);
        if !hourly {
            begin = begin.max(ready);
        }
        let mut spans = Vec::new();
        for &[a, b] in off.iter().chain(std::iter::once(&[w.end, w.end])) {
            let end = w.end.min(a);
            if end > begin.max(ready) {
                spans.push((begin, end, (end - begin - MARGIN).max(1)));
            }
            begin = begin.max(b);
            if begin >= w.end {
                break;
            }
        }
        let len: i64 = spans.iter().map(|s| s.2).sum();
        if len == 0 {
            return None;
        }
        // 1 小时窗口若每轮只在剩余时间内重新抽样，执行点会不断挤向窗尾。
        // 同一账号沿用小时内的固定偏移，实际执行时间仍服从滚动冷却。
        let salt = if hourly { 0 } else { w.start };
        let digest = Sha256::new()
            .chain_update(b"inspection/time/v1")
            .chain_update(salt.to_le_bytes())
            .chain_update(id.as_bytes())
            .finalize();
        // 固定相对位置。按比例映射才能让冷却只变化几毫秒时，计划点也只微调几毫秒。
        let sample = u64::from_le_bytes(digest[..8].try_into().unwrap());
        let mut rank = ((u128::from(sample) * len as u128) >> 64) as i64;
        for (a, b, size) in spans {
            if rank < size {
                let at = (a + rank).max(ready);
                return (at < b).then_some(at);
            }
            rank -= size;
        }
        None
    }
}

pub struct Current {
    pub window: Window,
    pub calendar: Calendar,
}
impl Current {
    pub fn new(plan: &Plan, now: i64) -> Option<Self> {
        if !plan.config.automatic || plan.config.inspection_mode == InspectionMode::Interval {
            return None;
        }
        let window = Window::at(now, plan.config.interval);
        Some(Self {
            window,
            calendar: Calendar::new(plan, window.start, window.end),
        })
    }
    pub fn due(&self, plan: &Plan, id: &str, now: i64, state: Timing) -> bool {
        now < self.window.end
            && self
                .calendar
                .schedule(plan, id, self.window, state)
                .is_some_and(|at| now >= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::DAY;
    fn plan(n: usize, rotation: bool, interval: u8, at: i64) -> Plan {
        let ids = (0..n).map(|i| format!("account-{i}")).collect();
        Plan::default().update(
            Config {
                rotation,
                automatic: true,
                interval,
                methods: vec![Method::Candy, Method::Ding, Method::Paths],
                ..Config::default()
            },
            &ids,
            at,
        )
    }
    #[test]
    fn global_progression_is_continuous_even_for_windows_longer_than_one_day() {
        let p = plan(2, false, 4, DAY);
        for h in [1, 4, 5, 24, 25, 168] {
            let w = Window::at(20 * DAY, h);
            assert_eq!(Window::at(w.end - 1, h), w);
            assert_eq!(Window::at(w.end, h).start, w.end);
            assert_eq!(w.method(&p.config, 0), w.method(&p.config, 1));
            assert_ne!(
                w.method(&p.config, 1),
                Window::at(w.end, h).method(&p.config, 1)
            );
        }
        let day = 2 * DAY - OFFSET;
        for i in 0..6 {
            let w = Window::at(day + i * 4 * HOUR, 4);
            assert_eq!(w.start, day + i * 4 * HOUR);
            assert_eq!(w.method(&p.config, 12), p.config.methods[(i % 3) as usize]);
        }
        let mut c = p.config;
        c.inspection_mode = InspectionMode::Individual;
        assert_eq!(Window::at(day, 4).method(&c, 1), Method::Ding);
    }
    #[test]
    fn stable_times_intersect_every_duty_segment_and_preserve_cooldown() {
        let t = 10 * DAY + 7654321;
        for h in [1, 2, 4, 7, 26, 168] {
            let p = plan(13, true, h, t);
            let w = Window::at(t, h);
            let cal = Calendar::new(&p, w.start, w.end);
            let second = Calendar::new(&p, w.start, w.end + DAY);
            let mut distinct = std::collections::BTreeSet::new();
            for id in p.rows.keys() {
                let state = Timing {
                    ready: t + 1234,
                    automatic: 0,
                };
                let result = cal.schedule(&p, id, w, state);
                assert_eq!(result, second.schedule(&p, id, w, state));
                if let Some(x) = result {
                    assert!((state.ready..w.end).contains(&x));
                    assert!(!p.resting(x).contains_key(id.as_str()));
                    distinct.insert(x);
                    assert_eq!(
                        cal.schedule(
                            &p,
                            id,
                            w,
                            Timing {
                                automatic: x,
                                ready: x + HOUR
                            }
                        ),
                        None
                    );
                }
            }
            assert!(distinct.len() >= 7);
        }
    }
    #[test]
    fn split_windows_and_boundary_cooldown_are_never_sampled_outside_duty() {
        let p = plan(3, true, 4, DAY);
        let w = Window::at(DAY, 4);
        let c = Calendar::new(&p, w.start, w.end);
        let off = [[w.start + HOUR, w.start + 3 * HOUR]];
        let mut before = 0;
        for i in 0..100 {
            let x = c.pick(&i.to_string(), w, &off, DAY, 0).unwrap();
            assert!(x < off[0][0] || x >= off[0][1]);
            before += usize::from(x < off[0][0]);
        }
        assert!((25..75).contains(&before));
        assert_eq!(c.pick("a", w, &[[w.start, w.end]], DAY, 0), None);
        assert_eq!(c.pick("a", w, &off, DAY, w.end), None);
        assert_eq!(c.pick("a", w, &off, DAY, w.end - 5000), Some(w.end - 5000));
        assert!(c.pick("a", w, &off, DAY, w.start + HOUR).unwrap() >= w.start + 3 * HOUR);
    }
    #[test]
    fn slight_changes_to_cooldown_never_redraw_an_entire_window() {
        let p = plan(1, false, 4, DAY);
        let w = Window::at(2 * DAY, 4);
        let calendar = Calendar::new(&p, w.start, w.end);
        for i in 0..100 {
            let when = |delta| {
                calendar
                    .pick(&i.to_string(), w, &[], DAY, w.start + HOUR + delta)
                    .unwrap()
            };
            assert!((0..=100).contains(&(when(100) - when(0))));
        }
    }
    #[test]
    fn late_join_and_one_hour_guard_survive_a_restart() {
        let at = 5 * DAY + HOUR - 120_000;
        let p = plan(1, false, 1, at);
        let s = Current::new(&p, at).unwrap();
        let id = "account-0";
        let first = s
            .calendar
            .schedule(&p, id, s.window, Timing::default())
            .unwrap();
        assert!(first >= at);
        assert!(!s.due(&p, id, first - 1, Timing::default()));
        assert!(s.due(&p, id, first, Timing::default()));
        assert!(!s.due(&p, id, s.window.end, Timing::default()));
        let state = Timing {
            automatic: first,
            ready: first + HOUR,
        };
        let next = Current::new(&p, s.window.end).unwrap();
        assert!(!next.due(&p, id, state.ready - 1, state));
        assert!(next.due(&p, id, state.ready, state));
    }
}
