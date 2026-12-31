//! 账号共享冷却记录。先以宿主版本认领，再执行，进程中断不重放。
pub mod budget;
pub mod comparison;
pub mod forecast;
pub mod gaps;
pub mod storage;
pub mod windows;
use crate::{
    host,
    model::{self, Method, ReasoningEffort, Usage},
    policy::{Plan, Scope},
};
use futures_util::{StreamExt, stream};
use gaps::Cause;
use gateway_plugin_sdk::client::CallCancellation;
use gateway_plugin_sdk::{ErrorCode, PluginFault, client::HostClient};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use storage::{Packed, RETENTION};
use windows::Current;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub at: i64,
    method: Method,
    manual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<(i64, u8)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    replacement: bool,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mapped_model: Option<String>,
    effort: Option<ReasoningEffort>,
    version: String,
    pub status: String,
    note: String,
    elapsed: i64,
    usage: Usage,
    requests: usize,
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Ledger {
    pub entries: Vec<Entry>,
    index: usize,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Sync {
    pub at: i64,
    cursor: usize,
    #[serde(default)]
    known: std::collections::BTreeSet<String>,
    #[serde(default)]
    sweep: usize,
    #[serde(default)]
    pub observations: gaps::Observations,
}
fn key(id: &str) -> String {
    format!("a-{:x}", Sha256::digest(id.as_bytes()))
}
fn conflict() -> PluginFault {
    PluginFault::new(ErrorCode::Conflict, "账号当前不能巡检")
}
pub async fn history(
    h: &HostClient,
    id: &str,
    start: i64,
    end: i64,
    now: i64,
) -> Result<Vec<Entry>, PluginFault> {
    let (mut ledger, _) = storage::read(h, &key(id)).await?;
    ledger
        .entries
        .retain(|e| e.at > start.max(now - RETENTION) && e.at <= end.min(now));
    for e in &mut ledger.entries {
        if e.status == "running" && now - e.at > 120_000 {
            e.status = "unknown".into();
            e.note = "执行中断或结果未确认".into()
        }
    }
    Ok(ledger.entries)
}
// 只把状态和时间传给时间轴，完整明细按格读取，避免 10 × 720 条明细超过管理桥响应限制。
#[derive(Default, Serialize)]
pub struct History {
    pub entries: std::collections::BTreeMap<String, Vec<Sample>>,
    pub gaps: std::collections::BTreeMap<String, Vec<gaps::Gap>>,
    pub latest: std::collections::BTreeMap<String, (i64, String)>,
    pub at: i64,
    pub last: std::collections::BTreeMap<String, i64>,
    requests: usize,
    tokens: Option<u64>,
    // 响应中只写当前页的短编号，不把执行条件重复传输数千次。
    #[serde(skip)]
    groups: std::collections::BTreeMap<String, usize>,
}
#[derive(Serialize)]
pub struct Sample {
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<(i64, u8, usize, bool)>,
    at: i64,
    status: String,
    method: Method,
    elapsed: i64,
}
pub fn filter(
    items: &mut Vec<Entry>,
    method: Option<Method>,
    config: &crate::policy::Config,
    target: Option<&str>,
) {
    items.retain(|e| {
        method.is_none_or(|m| m == e.method)
            && target.is_none_or(|upstream| {
                e.key_id.as_ref() == Some(&config.key)
                    && e.mapped_model.as_deref() == Some(upstream)
                    && e.model == config.model
                    && e.effort == config.effort
                    && e.version == e.method.version()
            })
    });
}
impl History {
    pub fn new(at: i64) -> Self {
        Self {
            at,
            ..Default::default()
        }
    }
    pub fn add(&mut self, id: String, items: Vec<Entry>, windows: bool) {
        let mut samples = Vec::with_capacity(items.len());
        for e in items {
            let window = if windows {
                let Some((start, hours)) = e.window else {
                    continue;
                };
                let signature =
                    serde_json::json!([e.key_id, e.model, e.mapped_model, e.effort, e.version])
                        .to_string();
                let n = self.groups.len();
                let group = *self.groups.entry(signature).or_insert(n);
                Some((start, hours, group, e.replacement))
            } else {
                e.window
                    .map(|(start, hours)| (start, hours, 0, e.replacement))
            };
            self.requests += e.requests;
            for n in [e.usage.input_tokens, e.usage.output_tokens]
                .into_iter()
                .flatten()
            {
                self.tokens = Some(self.tokens.unwrap_or_default().saturating_add(n));
            }
            samples.push(Sample {
                window,
                at: e.at,
                status: e.status,
                method: e.method,
                elapsed: e.elapsed,
            });
        }
        self.entries.insert(id, samples);
    }
}

fn on_duty(plan: &Plan, id: &str, at: i64) -> bool {
    plan.rows.contains_key(id) && (!plan.config.rotation || !plan.resting(at).contains_key(id))
}
async fn check(
    h: &HostClient,
    plan: &Plan,
    id: &str,
    revision: Option<u64>,
) -> Result<String, PluginFault> {
    let access = crate::catalog::access(h, &plan.config, &[id.to_owned()], false).await?;
    if !access.allowed.contains(id) {
        return Err(PluginFault::new(
            ErrorCode::PermissionDenied,
            "当前 Key 没有此账号或模型权限",
        ));
    }
    let (current, v) = host::get::<Plan>(h, "plan").await?;
    if v != revision || !on_duty(&current, id, host::now()) {
        return Err(conflict());
    }
    access.target.ok_or_else(conflict)
}

pub enum Origin<'a> {
    Manual(Method),
    Automatic,
    Comparison(&'a comparison::Batch),
}
pub async fn inspect(
    h: &HostClient,
    plan: &Plan,
    revision: Option<u64>,
    id: &str,
    origin: Origin<'_>,
    cycle: Option<&Current>,
    cancel: &CallCancellation,
) -> Result<Entry, PluginFault> {
    let c = &plan.config;
    let k = key(id);
    let (data, v) = host::get::<Packed>(h, &k).await?;
    let manual = match origin {
        Origin::Manual(_) => true,
        Origin::Automatic => false,
        Origin::Comparison(b) => b.mode == comparison::Mode::Now,
    };
    let cycle = cycle.filter(|_| !manual);
    let now = host::now();
    let ready = if let Some(active) = cycle {
        active.due(plan, id, now, data.timing()?)
    } else {
        v.is_none() || data.due(now, if manual { 1 } else { c.interval })
    };
    if !ready || !on_duty(plan, id, now) {
        return Err(conflict());
    }
    let mut book = if v.is_some() {
        data.unpack()?
    } else {
        Ledger::default()
    };
    if matches!(origin, Origin::Manual(_)) {
        storage::track(h, &k).await?;
    }
    let method = match origin {
        Origin::Manual(m) => m,
        Origin::Comparison(b) => b.method,
        Origin::Automatic if c.automatic && !c.methods.is_empty() => {
            let m = cycle.map_or_else(
                || c.methods[book.index % c.methods.len()],
                |active| active.window.method(c, book.index),
            );
            if c.inspection_mode != crate::policy::InspectionMode::Global {
                book.index = book.index.wrapping_add(1);
            }
            m
        }
        Origin::Automatic => return Err(conflict()),
    };
    let tasks = model::tasks(method);
    let target = check(h, plan, id, revision).await?;
    if matches!(origin,Origin::Comparison(b) if b.target!=target)
        || host::availability(h, &[id.to_owned()])
            .await?
            .get(id)
            .is_none_or(|s| s.blocked.is_some())
    {
        return Err(conflict());
    }
    let at = host::now();
    if cycle.is_some_and(|a| at >= a.window.end) || !on_duty(plan, id, at) {
        return Err(conflict());
    }
    let mut e = Entry {
        at,
        method,
        manual,
        window: cycle.map(|a| (a.window.start, c.interval)),
        replacement: !manual && matches!(origin, Origin::Comparison(_)),
        model: c.model.clone(),
        key_id: Some(c.key.clone()),
        mapped_model: Some(target.clone()),
        effort: c.effort,
        version: method.version().into(),
        status: "running".into(),
        note: "已认领，等待结果".into(),
        elapsed: 0,
        usage: Usage::default(),
        requests: 0,
    };
    book.entries.retain(|entry| at - entry.at < RETENTION);
    book.entries.push(e.clone());
    let packed = Packed::pack(&book)?;
    let count = tasks.len();
    let mut reset = budget::reserve(h, c.daily_limit, count).await?;
    let claim = match host::put(h, &k, &packed, v).await {
        Ok(claim) => claim,
        Err(err) => {
            if err.code == ErrorCode::Conflict {
                budget::release_unclaimed(h, reset, count).await;
            }
            return Err(err);
        }
    };
    let mut outputs = Vec::new();
    for task in tasks {
        if cancel.is_cancelled()
            || check(h, plan, id, revision).await.ok().as_ref() != Some(&target)
        {
            e.status = "skipped".into();
            e.note = "排班、授权或执行状态发生变化".into();
            break;
        }
        if host::now() >= reset {
            match budget::reserve(h, c.daily_limit, count - e.requests).await {
                Ok(next) => reset = next,
                Err(_) => {
                    e.status = "skipped".into();
                    e.note = "跨日后未能预留新一天的巡检预算".into();
                    break;
                }
            }
        }
        if outputs.is_empty() {
            let now = host::now();
            if cycle.is_some_and(|a| now >= a.window.end) || !on_duty(plan, id, now) {
                e.status = "skipped".into();
                e.note = "窗口或值班时段已结束".into();
                break;
            }
            e.at = now;
        }
        e.requests += 1;
        match model::ask(h, id, c, task, &mut e.usage, cancel).await {
            Ok(out) => outputs.push(out),
            Err(note) => {
                e.status = "error".into();
                e.note = note;
                break;
            }
        }
    }
    if outputs.len() == count {
        let (status, note) = if method == Method::Fingerprint {
            let model = target;
            tokio::task::spawn_blocking(move || model::fingerprint(&model, &outputs))
                .await
                .map_err(|_| host::invalid())?
        } else {
            model::grade(method, &outputs[0].text)
        };
        e.status = status.into();
        e.note = note;
    }
    e.elapsed = host::now() - e.at;
    *book.entries.last_mut().unwrap() = e.clone();
    host::put(h, &k, &Packed::pack(&book)?, Some(claim)).await?;
    Ok(e)
}

pub async fn reconcile(h: &HostClient, cancel: &CallCancellation) -> Result<(), PluginFault> {
    let (old, rev) = host::get::<Plan>(h, "plan").await?;
    if rev.is_none() {
        return Ok(());
    }
    let accounts = host::directory(h).await?;
    let ids = host::eligible(&accounts, &old.config.scope);
    let mut config = old.config.clone();
    if let Scope::Fixed(list) = &mut config.scope {
        list.retain(|id| accounts.iter().any(|a| &a.id == id));
    }
    let plan = old.update(config, &ids, host::now());
    let revision = if plan != old {
        Some(host::put(h, "plan", &plan, rev).await?)
    } else {
        rev
    };
    let (mut sync, v) = host::get::<Sync>(h, "sync").await?;
    sync.at = host::now();
    sync.known.extend(old.rows.keys().map(|id| key(id)));
    storage::sweep(h, &mut sync, &accounts, revision).await?;
    let mut due = vec![];
    let slots = if plan.config.automatic && !ids.is_empty() {
        budget::view(h)
            .await?
            .remaining(plan.config.daily_limit)
            .min(3)
    } else {
        0
    };
    let cycle = Current::new(&plan, sync.at);
    if slots > 0 || cycle.is_some() {
        // 游标跨维护轮推进，限制单轮私有状态读取和模型并发。
        let ids = plan.ids();
        let rest = plan.resting(sync.at);
        for _ in 0..ids.len().min(24) {
            let id = &ids[sync.cursor % ids.len()];
            sync.cursor = (sync.cursor + 1) % ids.len();
            if plan.config.rotation && rest.contains_key(id.as_str()) {
                if let Some(active) = &cycle
                    && active
                        .calendar
                        .breaks(id)
                        .contains(&[active.window.start, active.window.end])
                {
                    sync.observations
                        .observe(cycle.as_ref(), revision, id, Cause::Rest);
                }
                continue;
            }
            let (book, version) = host::get::<Packed>(h, &key(id)).await?;
            let ready = if let Some(active) = &cycle {
                let timing = book.timing()?;
                if timing.automatic < active.window.start && timing.ready >= active.window.end {
                    sync.observations
                        .observe(cycle.as_ref(), revision, id, Cause::Cooldown);
                }
                active.due(&plan, id, sync.at, timing)
            } else {
                version.is_none() || book.due(sync.at, plan.config.interval)
            };
            if ready && slots == 0 {
                sync.observations
                    .observe(cycle.as_ref(), revision, id, Cause::Budget);
            } else if ready {
                due.push((book.last, id.clone()))
            }
        }
    }
    // 每轮在游标覆盖的窗口内优先照顾最久未测的账号。相同时间保持游标顺序。
    due.sort_by_key(|(last, _)| *last);
    let mut due = due.into_iter().map(|(_, id)| id).collect::<Vec<_>>();
    let admission = async {
        if due.is_empty() {
            return Ok::<(), PluginFault>(());
        }
        let status = host::availability(h, &due).await?;
        due.retain(|id| {
            let Some(s) = status.get(id) else {
                return false;
            };
            if let Some(reason) = s.blocked {
                sync.observations
                    .observe(cycle.as_ref(), revision, id, Cause::blocked(reason));
                return false;
            }
            true
        });
        if !due.is_empty() {
            let access = crate::catalog::access(h, &plan.config, &due, false).await?;
            due.retain(|id| {
                let allowed = access.allowed.contains(id);
                if !allowed {
                    sync.observations
                        .observe(cycle.as_ref(), revision, id, Cause::Access);
                }
                allowed
            });
        }
        for id in &due {
            sync.observations
                .observe(cycle.as_ref(), revision, id, Cause::Missed);
        }
        due.truncate(slots);
        Ok(())
    }
    .await;
    // 即使临时无法核验账号或模型，清理进度与扫描游标也应提交，避免大名单一直卡在同一批。
    host::put(h, "sync", &sync, v).await?;
    admission?;
    let batch = comparison::claim(h, &plan, revision, &accounts, &mut due).await?;
    let work = stream::iter(due.into_iter().enumerate())
        .map(|(i, id)| {
            let plan = &plan;
            let active = cycle.as_ref();
            let group = batch.as_ref().filter(|b| b.running(&id));
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(i as u64 * 1500)).await;
                let result = inspect(
                    h,
                    plan,
                    revision,
                    &id,
                    group.map_or(Origin::Automatic, Origin::Comparison),
                    active,
                    cancel,
                )
                .await;
                if let Some(b) = group {
                    comparison::finish(h, b, &id, &result).await?;
                }
                result
            }
        })
        .buffer_unordered(3);
    futures_util::pin_mut!(work);
    let mut failure = None;
    while let Some(result) = work.next().await {
        if let Err(e) = result
            && !matches!(
                e.code,
                ErrorCode::Conflict | ErrorCode::PermissionDenied | ErrorCode::Rejected
            )
        {
            failure = Some(e)
        }
    }
    failure.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::HOUR;
    #[test]
    fn cooldown_uses_elapsed_time_not_hour_buckets() {
        let at = 11 * HOUR - 60_000;
        let book = Ledger {
            entries: vec![Entry {
                at,
                method: Method::Candy,
                manual: false,
                window: None,
                replacement: false,
                model: "test".into(),
                key_id: None,
                mapped_model: None,
                effort: None,
                version: "v1".into(),
                status: "miss".into(),
                note: String::new(),
                elapsed: 1,
                usage: Usage::default(),
                requests: 1,
            }],
            index: 1,
        };
        let mut book = Packed::pack(&book).unwrap();
        assert!(!book.due(11 * HOUR, 1));
        assert!(!book.due(at + HOUR - 1, 1));
        assert!(book.due(at + HOUR, 1));
        assert!(!book.due(at + HOUR, 2));
        let mut both = book.unpack().unwrap();
        let mut manual = both.entries[0].clone();
        manual.manual = true;
        manual.at += HOUR;
        both.entries.push(manual);
        let mut latest = Packed::pack(&both).unwrap();
        assert_eq!(latest.timing().unwrap().automatic, at);
        assert_eq!(latest.timing().unwrap().ready, at + 2 * HOUR);
        // 升级前的压缩记录缺少最后一次自动巡检时间。
        let mut legacy = serde_json::to_value(&latest).unwrap();
        legacy.as_object_mut().unwrap().remove("last_auto");
        latest = serde_json::from_value(legacy).unwrap();
        assert_eq!(latest.timing().unwrap().automatic, at);
        let mut running = book.unpack().unwrap();
        running.entries[0].status = "running".into();
        book = Packed::pack(&running).unwrap();
        assert!(!book.due(at + HOUR, 1));
        assert!(book.due(at + HOUR + 120_000, 1));
    }
}
