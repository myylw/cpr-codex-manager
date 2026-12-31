//! 同一时刻只保留一组横评。先按版本登记执行中，宿主中断后不补发。
//! 下轮模式只替换原来已经到期的题，不独立唤醒账号，也不推进普通题目的游标。
use super::{
    Entry, budget, conflict, key, on_duty,
    storage::{Packed, RETENTION},
};
use crate::{
    catalog, host,
    model::{Method, ReasoningEffort},
    policy::{DAY, HOUR, Plan},
};
use gateway_plugin_sdk::{ErrorCode, PluginFault, client::HostClient};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
const KEY: &str = "comparison";
const LIMIT: usize = 50;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Now,
    Next,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Row {
    status: String,
    note: String,
    at: i64,
    elapsed: i64,
}
impl Row {
    fn new(status: &str, note: &str) -> Self {
        Self {
            status: status.into(),
            note: note.into(),
            at: 0,
            elapsed: 0,
        }
    }
    fn waiting(&self) -> bool {
        self.status == "waiting"
    }
    fn skip(&mut self, note: &str) {
        *self = Self::new("skipped", note);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: String,
    revision: u64,
    pub method: Method,
    version: String,
    pub mode: Mode,
    key_id: String,
    model: String,
    pub target: String,
    effort: Option<ReasoningEffort>,
    created_at: i64,
    expires_at: i64,
    rows: BTreeMap<String, Row>,
}

#[derive(Serialize)]
pub struct View {
    batch: Option<Batch>,
    serial: Option<u64>,
}

impl View {
    pub(super) fn replacement(&self, id: &str) -> Option<(Method, i64)> {
        let b = self.batch.as_ref()?;
        (b.mode == Mode::Next && b.rows.get(id)?.waiting()).then_some((b.method, b.expires_at))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    revision: u64,
    method: Method,
    mode: Mode,
    ids: BTreeSet<String>,
    target: Option<String>,
    serial: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    id: String,
}

impl Batch {
    fn active(&self) -> bool {
        self.rows
            .values()
            .any(|r| r.waiting() || r.status == "running")
    }
    pub fn running(&self, id: &str) -> bool {
        self.rows.get(id).is_some_and(|r| r.status == "running")
    }
    fn expire(&mut self, revision: Option<u64>, now: i64) -> bool {
        let mut changed = false;
        for row in self.rows.values_mut() {
            if row.status == "running" && now - row.at > 120_000 {
                row.status = "unknown".into();
                row.note = "任务中断，结果未确认".into();
                changed = true;
            }
            if row.waiting() {
                if now >= self.expires_at {
                    row.skip("等待超时");
                    changed = true;
                } else if Some(self.revision) != revision || self.method.version() != self.version {
                    row.skip("设置、名单或题目版本已变化");
                    changed = true;
                }
            }
        }
        changed
    }
}

pub async fn view(h: &HostClient, rev: Option<u64>) -> Result<View, PluginFault> {
    let (mut batch, serial) = host::get::<Option<Batch>>(h, KEY).await?;
    let now = host::now();
    if let Some(b) = batch.as_mut() {
        b.expire(rev, now);
    }
    Ok(View {
        batch: batch.filter(|b| now - b.created_at < RETENTION),
        serial,
    })
}

pub async fn prepare(
    h: &HostClient,
    plan: &Plan,
    rev: Option<u64>,
    q: Request,
    start: bool,
) -> Result<View, PluginFault> {
    let c = &plan.config;
    let now = host::now();
    if q.ids.is_empty()
        || q.ids.len() > LIMIT
        || q.method == Method::Fingerprint
        || (q.mode == Mode::Next && !c.automatic)
    {
        return Err(PluginFault::new(
            ErrorCode::InvalidInput,
            "横评仅支持轻量题，最多 50 个账号",
        ));
    }
    let prev = view(h, rev).await?;
    if Some(q.revision) != rev
        || prev.batch.is_some_and(|b| b.active())
        || (start && q.serial != prev.serial)
    {
        return Err(conflict());
    }
    let live = host::eligible(&host::directory(h).await?, &c.scope);
    if q.ids
        .iter()
        .any(|id| !live.contains(id) || !plan.rows.contains_key(id))
    {
        return Err(conflict());
    }
    let ids: Vec<_> = q.ids.into_iter().collect();
    let access = catalog::access(h, c, &ids, true).await?;
    let target = access.target.ok_or_else(conflict)?;
    if start && q.target.as_ref() != Some(&target) {
        return Err(conflict());
    }
    let availability = host::availability(h, &ids).await?;
    let mut rows = BTreeMap::new();
    let mut remaining = budget::view(h).await?.remaining(c.daily_limit);
    for id in ids {
        let mut row = Row::new("waiting", "");
        if !access.allowed.contains(&id) {
            row.skip(if access.restricted.contains(&id) {
                "模型受限"
            } else {
                "未授权"
            });
        } else if q.mode == Mode::Now {
            if !on_duty(plan, &id, now) {
                row.skip("轮休中");
            } else if let Some(reason) = availability.get(&id).ok_or_else(conflict)?.blocked {
                row.skip(reason);
            } else {
                let (last, v) = host::get::<Packed>(h, &key(&id)).await?;
                if v.is_some() && !last.due(now, 1) {
                    row.skip("冷却中");
                } else if remaining == 0 {
                    row.skip("今日预算不足");
                } else {
                    remaining -= 1;
                }
            }
        }
        rows.insert(id, row);
    }
    let batch = Batch {
        id: uuid::Uuid::now_v7().to_string(),
        revision: q.revision,
        method: q.method,
        version: q.method.version().into(),
        mode: q.mode,
        key_id: c.key.clone(),
        model: c.model.clone(),
        target,
        effort: c.effort,
        created_at: now,
        expires_at: now
            + if q.mode == Mode::Next {
                DAY + i64::from(c.interval) * HOUR
            } else {
                HOUR / 2
            },
        rows,
    };
    let serial = if start {
        if !batch.active() || host::get::<Plan>(h, "plan").await?.1 != rev {
            return Err(conflict());
        }
        Some(host::put(h, KEY, &batch, prev.serial).await?)
    } else {
        prev.serial
    };
    Ok(View {
        batch: Some(batch),
        serial,
    })
}

pub async fn stop(h: &HostClient, rev: Option<u64>, q: Stop) -> Result<View, PluginFault> {
    let View { batch, serial } = view(h, rev).await?;
    let mut b = batch.filter(|b| b.id == q.id).ok_or_else(conflict)?;
    for row in b.rows.values_mut().filter(|r| r.waiting()) {
        row.skip("已停止");
    }
    let v = host::put(h, KEY, &b, serial).await?;
    Ok(View {
        batch: Some(b),
        serial: Some(v),
    })
}

// 插入本轮手动横评或认领已到期的自动巡检。与普通任务合计最多 3 个。
pub async fn claim(
    h: &HostClient,
    plan: &Plan,
    revision: Option<u64>,
    accounts: &[host::Account],
    due: &mut Vec<String>,
) -> Result<Option<Batch>, PluginFault> {
    let (batch, serial) = host::get::<Option<Batch>>(h, KEY).await?;
    let Some(mut b) = batch else { return Ok(None) };
    let now = host::now();
    let mut changed = b.expire(revision, now);
    let live = accounts.iter().map(|a| &a.id).collect::<BTreeSet<_>>();
    let before = b.rows.len();
    b.rows.retain(|id, _| live.contains(id));
    if b.rows.is_empty() || now - b.created_at >= RETENTION {
        host::put(h, KEY, &Option::<Batch>::None, serial).await?;
        return Ok(None);
    }
    changed |= before != b.rows.len();
    if b.mode == Mode::Now && b.rows.values().any(Row::waiting) {
        let slots = budget::view(h)
            .await?
            .remaining(plan.config.daily_limit)
            .min(3);
        if slots == 0 {
            for row in b.rows.values_mut().filter(|r| r.waiting()) {
                row.skip("今日预算不足");
            }
            changed = true;
        } else {
            let mut jobs = b
                .rows
                .iter()
                .filter(|(_, r)| r.waiting())
                .take(slots)
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            due.retain(|id| !jobs.contains(id));
            jobs.append(due);
            jobs.truncate(slots);
            *due = jobs;
        }
    }
    let mut selected = BTreeSet::new();
    for id in due.iter() {
        if let Some(row) = b.rows.get_mut(id)
            && row.waiting()
        {
            row.status = "running".into();
            row.at = now;
            selected.insert(id.clone());
            changed = true;
        }
    }
    if changed {
        host::put(h, KEY, &b, serial).await?;
    }
    // 只返回本轮新认领的 ID。上一轮没有回执的任务永不重放。
    b.rows.retain(|id, _| selected.contains(id));
    Ok((!selected.is_empty()).then_some(b))
}

pub async fn finish(
    h: &HostClient,
    batch: &Batch,
    id: &str,
    result: &Result<Entry, PluginFault>,
) -> Result<(), PluginFault> {
    for _ in 0..6 {
        let (data, rev) = host::get::<Option<Batch>>(h, KEY).await?;
        let Some(mut b) = data.filter(|b| b.id == batch.id && b.running(id)) else {
            return Ok(());
        };
        let row = b.rows.get_mut(id).ok_or_else(conflict)?;
        match result {
            Ok(e) => {
                row.status = e.status.clone();
                row.note = e.note.clone();
                row.at = e.at;
                row.elapsed = e.elapsed;
            }
            Err(e) => match e.code {
                ErrorCode::Conflict | ErrorCode::PermissionDenied => {
                    row.skip("已休息、冷却或权限发生变化")
                }
                ErrorCode::Rejected => row.skip("今日预算不足"),
                _ => {
                    row.status = "unknown".into();
                    row.note = "未确认执行结果".into();
                }
            },
        }
        match host::put(h, KEY, &b, rev).await {
            Ok(_) => return Ok(()),
            Err(e) if e.code == ErrorCode::Conflict => continue,
            Err(e) => return Err(e),
        }
    }
    Err(conflict())
}
