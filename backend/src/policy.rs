//! 时间单位为 UTC 毫秒。预览和调度共享半开区间，临时补位只影响本次选号。
use crate::model::{Method, ReasoningEffort};
use gateway_plugin_sdk::call::policy::{
    AccountScheduleCandidate as Candidate, AccountScheduleDecision as Decision,
    AccountScheduleRole as Role,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};
pub const HOUR: i64 = 3_600_000;
pub const DAY: i64 = 24 * HOUR;
pub const LIMIT: usize = 500;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Capacity,
    Balanced,
    Rest,
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "ids",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Scope {
    All,
    Groups(Vec<String>),
    Fixed(Vec<String>),
}
impl Scope {
    pub fn includes(&self, id: &str, groups: &[String]) -> bool {
        match self {
            Self::All => true,
            Self::Fixed(ids) => ids.iter().any(|s| s == id),
            Self::Groups(ids) => groups.iter().any(|g| ids.contains(g)),
        }
    }
}
// 缺失字段只可能来自旧配置。保留原有的滚动间隔和独立游标。
#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InspectionMode {
    Global,
    Individual,
    #[default]
    Interval,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Backfill {
    Strict,
    // 缺少此字段的已保存方案沿用原策略，新实例由 Config::default 选择严格轮休。
    #[default]
    Available,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub rotation: bool,
    #[serde(default)]
    pub backfill: Backfill,
    pub scope: Scope,
    pub style: Style,
    pub preset_version: u8,
    pub hours: u8,
    pub minimum: Option<usize>,
    pub automatic: bool,
    #[serde(default)]
    pub inspection_mode: InspectionMode,
    #[serde(default)]
    pub daily_limit: Option<usize>,
    pub key: String,
    pub model: String,
    pub effort: Option<ReasoningEffort>,
    pub interval: u8,
    pub methods: Vec<Method>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            rotation: false,
            backfill: Backfill::Strict,
            scope: Scope::All,
            style: Style::Balanced,
            preset_version: 1,
            hours: 8,
            minimum: None,
            automatic: false,
            daily_limit: None,
            key: String::new(),
            model: String::new(),
            effort: None,
            interval: 4,
            inspection_mode: InspectionMode::Global,
            methods: vec![Method::Candy, Method::Ding],
        }
    }
}
impl Config {
    pub fn valid(&self) -> bool {
        self.preset_version == 1
            && self.hours <= 16
            && self.minimum.is_none_or(|v| (1..=LIMIT).contains(&v))
            && (1..=168).contains(&self.interval)
            && self.daily_limit.is_none_or(|n| (1..=36000).contains(&n))
            && self.model.len() <= 256
            && self.key.len() <= 256
            && self.model.trim() == self.model
            && !self.model.chars().any(char::is_control)
            && self.methods.len() <= Method::LIGHT.len()
            && !self.methods.contains(&Method::Fingerprint)
            && self
                .methods
                .iter()
                .enumerate()
                .all(|(i, m)| !self.methods[..i].contains(m))
            && (!self.automatic
                || (!self.methods.is_empty() && !self.key.is_empty() && !self.model.is_empty()))
            && match &self.scope {
                Scope::All => true,
                Scope::Fixed(ids) | Scope::Groups(ids) => {
                    ids.len() <= LIMIT && ids.iter().all(|s| !s.is_empty() && s.len() <= 256)
                }
            }
    }
    // 返回用户所需下限和可行休息时长。人数不足时保留用户原始下限用于提示。
    pub fn limits(&self, n: usize) -> (usize, i64) {
        if n == 0 {
            return (self.minimum.unwrap_or(0), 0);
        }
        let r = usize::from(self.hours) * 60;
        let k = self.minimum.unwrap_or((n * (1440 - r) / 1440).max(1));
        (k, r.min(n.saturating_sub(k) * 1440 / n) as i64 * 60_000)
    }
}
#[derive(Default, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub config: Config,
    pub rows: BTreeMap<String, Slot>,
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Slot {
    first: i64,
    carry: Option<(i64, i64)>,
    #[serde(default)]
    pub since: i64,
}

impl Slot {
    fn last(&self, at: i64) -> i64 {
        at - (at - self.first).rem_euclid(DAY)
    }
    fn next(&self, at: i64) -> i64 {
        if self.first > at {
            self.first
        } else {
            self.last(at) + DAY
        }
    }
    fn window(&self, at: i64, duration: i64) -> Option<(i64, i64)> {
        if at >= self.first {
            let s = self.last(at);
            return (at < s + duration).then_some((s, s + duration));
        }
        self.carry.filter(|&(a, b)| a <= at && at < b)
    }
}
impl Plan {
    pub fn ids(&self) -> Vec<String> {
        self.rows.keys().cloned().collect()
    }
    pub fn update(&self, config: Config, ids: &BTreeSet<String>, at: i64) -> Self {
        let n = ids.len() as i64;
        if n == 0 {
            return Self {
                config,
                rows: BTreeMap::new(),
            };
        }
        let restart = config.automatic
            && (!self.config.automatic
                || self.config.interval != config.interval
                || self.config.inspection_mode != config.inspection_mode);
        if self.rows.keys().eq(ids.iter()) {
            let mut rows = self.rows.clone();
            if restart {
                for s in rows.values_mut() {
                    s.since = at;
                }
            }
            if config.hours != self.config.hours || config.minimum != self.config.minimum {
                let duration = config.limits(ids.len()).1;
                for slot in rows.values_mut() {
                    if let Some((a, b)) = &mut slot.carry {
                        *b = (*b).min(*a + duration)
                    }
                }
            }
            return Self { config, rows };
        }
        let old_duration = self.config.limits(self.rows.len()).1;
        let mut order: Vec<_> = ids.iter().collect();
        let stable = self.rows.is_empty() || !ids.iter().any(|id| self.rows.contains_key(id));
        let base = if stable {
            at.div_euclid(DAY) * DAY - DAY
        } else if old_duration == 0 {
            // 单号扩容或解除最低值班限制。先让原成员排休，新成员马上能接班。
            order.sort_by_key(|id| !self.rows.contains_key(*id));
            at
        } else {
            // 尚未轮到者保持相对顺序，新增成员排在他们之后，已休息者在末尾。
            order.sort_by_key(|id| match self.rows.get(*id) {
                Some(s) => (
                    if s.window(at, old_duration).is_some() {
                        2
                    } else {
                        0
                    },
                    s.next(at),
                ),
                None => (1, 0),
            });
            let latest = self
                .rows
                .values()
                .filter_map(|s| {
                    if at >= s.first {
                        Some(s.last(at))
                    } else {
                        s.carry.map(|(start, _)| start)
                    }
                })
                .max()
                .unwrap_or(at);
            (latest + DAY / n).max(at)
        };
        let rows = order
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                let first = base + (i as i64 * DAY + n / 2) / n;
                let carry = if stable {
                    None
                } else {
                    self.rows.get(id).and_then(|s| s.window(at, old_duration))
                };
                let since = self
                    .rows
                    .get(id)
                    .filter(|_| !restart)
                    .map_or(at, |s| s.since);
                (
                    id.clone(),
                    Slot {
                        first,
                        carry,
                        since,
                    },
                )
            })
            .collect();
        Self { config, rows }
    }
    pub fn resting(&self, at: i64) -> BTreeMap<&str, i64> {
        let (k, d) = self.config.limits(self.rows.len());
        if d == 0 {
            return BTreeMap::new();
        }
        let mut asleep: Vec<_> = self
            .rows
            .iter()
            .filter_map(|(id, s)| s.window(at, d).map(|(a, b)| (a, id.as_str(), b)))
            .collect();
        asleep.sort_unstable();
        asleep
            .into_iter()
            .take(self.rows.len().saturating_sub(k))
            .map(|(_, id, end)| (id, end))
            .collect()
    }
    pub fn schedule(&self, candidates: &[Candidate], at: i64) -> Decision {
        if !self.config.rotation {
            return Decision::Delegate;
        }
        let rest = self.resting(at);
        let mut blocked = Vec::new();
        let mut kept_ready = false;
        for c in candidates {
            if c.session_bound
                || matches!(c.role, Role::FollowOnly | Role::Pinned)
                || !rest.contains_key(c.account_id.as_str())
            {
                kept_ready |= c.available;
            } else {
                blocked.push(c)
            }
        }
        // 严格模式允许过滤本轮全部普通候选。可用性优先时保留一个补位或排队入口。
        if self.config.backfill == Backfill::Available
            && !kept_ready
            && (blocked.iter().any(|c| c.available) || blocked.len() == candidates.len())
            && let Some((i, _)) = blocked
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| (!c.available, rest[c.account_id.as_str()], &c.account_id))
        {
            blocked.remove(i);
        }
        if blocked.is_empty() {
            Decision::Delegate
        } else {
            Decision::DelegateFiltered {
                exclude_account_ids: blocked.into_iter().map(|c| c.account_id.clone()).collect(),
            }
        }
    }
    // 以休息开始时间和账号 ID 为序，和 resting 一样让先开始休息的账号优先。
    // 一次展开跨天的区间，避免逐分钟扫描。换名单留下的 carry 也参与最低值班约束。
    pub fn breaks(&self, start: i64, end: i64) -> BTreeMap<String, Vec<[i64; 2]>> {
        let n = self.rows.len();
        let (k, d) = self.config.limits(n);
        let mut out: BTreeMap<_, Vec<[i64; 2]>> =
            self.rows.keys().map(|id| (id.clone(), vec![])).collect();
        if d == 0 || start >= end {
            return out;
        }
        let mut spans = Vec::new();
        for (id, s) in &self.rows {
            if let Some((a, b)) = s.carry
                && a < end
                && b.min(s.first) > start
            {
                spans.push((a, id, b.min(s.first)));
            }
            let mut a = s.first.max(s.last(start));
            while a < end {
                if a + d > start {
                    spans.push((a, id, a + d));
                }
                a += DAY;
            }
        }
        spans.sort_unstable();
        let mut free = BinaryHeap::from(vec![Reverse(start); n - k]);
        for (a, id, b) in spans {
            let from = a.max(free.peek().unwrap().0);
            if from >= b {
                continue;
            }
            *free.peek_mut().unwrap() = Reverse(b);
            let list = out.get_mut(id).unwrap();
            let until = b.min(end);
            if let Some(prev) = list.last_mut()
                && prev[1] == from
            {
                prev[1] = until;
            } else {
                list.push([from, until]);
            }
        }
        out
    }
    pub fn preview(&self, at: i64) -> Preview {
        let n = self.rows.len();
        let (minimum, duration) = self.config.limits(n);
        let ranges = self.breaks(at, at + DAY);
        let mut changes = BTreeMap::from([(at, 0i64)]);
        for &[a, b] in ranges.values().flatten() {
            *changes.entry(a).or_default() -= 1;
            *changes.entry(b).or_default() += 1;
        }
        let (mut low, mut high, mut active) = (n, 0, n as i64);
        for (_, delta) in changes.range(..at + DAY) {
            active += delta;
            low = low.min(active as usize);
            high = high.max(active as usize);
        }
        Preview {
            at,
            minimum,
            duration,
            low,
            high,
            ranges,
        }
    }
}
#[derive(Serialize)]
pub struct Preview {
    pub at: i64,
    pub minimum: usize,
    pub duration: i64,
    pub low: usize,
    pub high: usize,
    pub ranges: BTreeMap<String, Vec<[i64; 2]>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ids(n: usize) -> BTreeSet<String> {
        (0..n).map(|i| format!("{i:03}")).collect()
    }
    fn plan(n: usize, hours: u8, minimum: Option<usize>) -> Plan {
        Plan::default().update(
            Config {
                rotation: true,
                hours,
                minimum,
                ..Config::default()
            },
            &ids(n),
            0,
        )
    }
    #[test]
    fn all_presets_and_small_pools() {
        for (n, r, k, min, max, actual) in [
            (0, 8, None, 0, 0, 0),
            (1, 12, None, 1, 1, 0),
            (2, 12, None, 1, 1, 12),
            (3, 4, None, 2, 3, 4),
            (3, 8, None, 2, 2, 8),
            (3, 12, None, 1, 2, 12),
            (3, 12, Some(2), 2, 2, 8),
            (4, 12, Some(2), 2, 2, 12),
            (3, 4, Some(5), 3, 3, 0),
        ] {
            let p = plan(n, r, k).preview(103);
            assert_eq!((p.low, p.high, p.duration), (min, max, actual * HOUR));
        }
    }
    #[test]
    fn forecast_matches_runtime_across_boundaries() {
        for n in 1..=20 {
            for r in 0..=16 {
                for minimum in [None, Some(1), Some(n / 2 + 1), Some(n + 1)] {
                    let plan = plan(n, r, minimum);
                    let p = plan.preview(123456);
                    assert!(p.low >= p.minimum.min(n));
                    for (id, ranges) in &p.ranges {
                        assert_eq!(ranges.iter().map(|[a, b]| b - a).sum::<i64>(), p.duration);
                        for [a, b] in ranges {
                            assert!(plan.resting(*a).contains_key(id.as_str()));
                            assert!(
                                !plan.resting(*b).contains_key(id.as_str()) || *b == p.at + DAY
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn joining_preserves_current_sleep_and_next_turn() {
        let old = plan(3, 8, None);
        let new = old.update(old.config.clone(), &ids(4), 10 * HOUR);
        assert_eq!(new.resting(10 * HOUR), BTreeMap::from([("001", 16 * HOUR)]));
        assert_eq!(new.resting(14 * HOUR).len(), 2);
        assert!(new.resting(16 * HOUR).contains_key("002"));
        assert!(new.resting(26 * HOUR).contains_key("003"));
        assert_eq!(new.update(new.config.clone(), &ids(4), 20 * HOUR), new);
    }
    #[test]
    fn multi_day_breaks_match_live_membership_and_minimum_after_changes() {
        let mut p = plan(7, 12, None);
        let mut at = 11 * HOUR;
        for (n, hours, min) in [(4, 16, 1), (15, 8, 11), (6, 13, 3), (2, 4, 2), (6, 12, 2)] {
            let mut c = p.config.clone();
            c.hours = hours;
            c.minimum = Some(min);
            p = p.update(c, &ids(n), at);
            let end = at + 8 * DAY;
            let intervals = p.breaks(at, end);
            let mut points = BTreeSet::from([at, end - 1]);
            for parts in intervals.values() {
                for [a, b] in parts {
                    assert!(*a >= at && *b <= end && a < b);
                    points.extend([*a, *b - 1, *b]);
                }
            }
            points.extend((at..end).step_by(1_800_000));
            for t in points.into_iter().filter(|&t| t < end) {
                let sleeping = p.resting(t);
                for (id, spans) in &intervals {
                    assert_eq!(
                        spans.iter().any(|[a, b]| *a <= t && t < *b),
                        sleeping.contains_key(id.as_str()),
                        "id {id} at {t} n {n}"
                    );
                }
            }
            at += 2 * HOUR;
        }
    }
    fn candidate(id: &str) -> Candidate {
        serde_json::from_value(serde_json::json!({"account_id":id,"session_bound":false,"role":"ordinary","available":true,"weight":1,"in_flight":0,"maximum_concurrency":5})).unwrap()
    }
    #[test]
    fn old_plans_keep_their_backfill_behavior() {
        let mut p = plan(3, 8, None);
        let mut old = serde_json::to_value(&p.config).unwrap();
        assert_eq!(old["backfill"], "strict");
        old.as_object_mut().unwrap().remove("backfill");
        p.config = serde_json::from_value(old).unwrap();
        assert_eq!(p.config.backfill, Backfill::Available);
        let rest = candidate("000");
        let mut ready = candidate("unknown");
        assert_eq!(
            p.schedule(std::slice::from_ref(&rest), 0),
            Decision::Delegate
        );
        assert_eq!(
            p.schedule(&[rest.clone(), ready.clone()], 0),
            Decision::DelegateFiltered {
                exclude_account_ids: vec!["000".into()]
            }
        );
        for role in [Role::Pinned, Role::FollowOnly, Role::Preferred] {
            let c = Candidate {
                role,
                session_bound: role == Role::Preferred,
                ..rest.clone()
            };
            assert_eq!(p.schedule(&[c, ready.clone()], 0), Decision::Delegate);
        }
        ready.available = false;
        assert_eq!(p.schedule(&[rest, ready], 0), Decision::Delegate);
    }
    #[test]
    fn strict_only_filters_ordinary_new_sessions_even_if_everyone_is_busy() {
        let mut p = plan(5, 12, None);
        let rest = candidate("000");
        let mut busy = candidate("001");
        busy.available = false;
        for candidates in [vec![rest.clone()], vec![rest.clone(), busy.clone()]] {
            assert_eq!(
                p.schedule(&candidates, 0),
                Decision::DelegateFiltered {
                    exclude_account_ids: vec!["000".into()]
                }
            );
        }
        for role in [Role::FollowOnly, Role::Pinned, Role::Ordinary] {
            let c = Candidate {
                role,
                session_bound: role == Role::Ordinary,
                ..rest.clone()
            };
            assert_eq!(p.schedule(&[c], 0), Decision::Delegate);
        }
        let before = p.breaks(0, DAY);
        p.config.backfill = Backfill::Available;
        assert_eq!(p.schedule(&[rest.clone(), busy], 0), Decision::Delegate);
        assert_eq!(before, p.breaks(0, DAY));
        p.config.rotation = false;
        p.config.backfill = Backfill::Strict;
        assert_eq!(p.schedule(&[rest], 0), Decision::Delegate);
    }
    #[test]
    fn single_account_expansion_makes_new_member_ready() {
        let old = plan(1, 12, None);
        let members = BTreeSet::from(["000".into(), "new".into()]);
        let new = old.update(old.config.clone(), &members, 14 * HOUR);
        assert_eq!(new.resting(14 * HOUR), BTreeMap::from([("000", 26 * HOUR)]));
        assert_eq!(new.resting(26 * HOUR), BTreeMap::from([("new", 38 * HOUR)]));
    }
    #[test]
    fn empty_scope_is_not_all() {
        assert!(!Scope::Groups(vec![]).includes("aa", &[]));
        assert!(!Scope::Fixed(vec![]).includes("aa", &["gg".into()]));
        assert!(Scope::Groups(vec!["gg".into()]).includes("aa", &["gg".into()]));
    }
}
