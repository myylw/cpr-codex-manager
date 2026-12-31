//! 账号共享冷却记录。先以宿主版本认领，再执行，进程中断不重放。
use crate::{
    host,
    model::{self, Method, ReasoningEffort, Usage},
    policy::{DAY, HOUR, Plan},
};
use futures_util::{StreamExt, stream};
use gateway_plugin_sdk::client::CallCancellation;
use gateway_plugin_sdk::{ErrorCode, PluginFault, client::HostClient};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub at: i64,
    method: Method,
    manual: bool,
    model: String,
    effort: Option<ReasoningEffort>,
    version: String,
    status: String,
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
}
fn key(id: &str) -> String {
    format!("a-{:x}", Sha256::digest(id.as_bytes()))
}
fn conflict() -> PluginFault {
    PluginFault::new(ErrorCode::Conflict, "账号当前不能巡检")
}
pub async fn history(h: &HostClient, id: &str) -> Result<Vec<Entry>, PluginFault> {
    let (mut ledger, _) = host::get::<Ledger>(h, &key(id)).await?;
    let now = host::now();
    ledger.entries.retain(|e| e.at > now - DAY);
    for e in &mut ledger.entries {
        if e.status == "running" && now - e.at > 120_000 {
            e.status = "unknown".into();
            e.note = "执行中断或结果未确认".into()
        }
    }
    Ok(ledger.entries)
}
impl Ledger {
    fn due(&self, now: i64, interval: u8) -> bool {
        self.entries.last().is_none_or(|e| {
            // 没有收到完成记录时，将父调用剩余预算也计入保护期。
            let uncertainty = if e.status == "running" { 120_000 } else { 0 };
            now - e.at >= HOUR * i64::from(interval.max(1)) + uncertainty
        })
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
) -> Result<(), PluginFault> {
    if !host::authorized(h, &plan.config, &[id.to_owned()])
        .await?
        .contains(id)
    {
        return Err(PluginFault::new(
            ErrorCode::PermissionDenied,
            "当前 Key 没有此账号或模型权限",
        ));
    }
    let (current, v) = host::get::<Plan>(h, "plan").await?;
    if v != revision || !on_duty(&current, id, host::now()) {
        return Err(conflict());
    }
    Ok(())
}

pub async fn inspect(
    h: &HostClient,
    plan: &Plan,
    revision: Option<u64>,
    id: &str,
    manual: Option<Method>,
    cancel: &CallCancellation,
) -> Result<Entry, PluginFault> {
    let c = &plan.config;
    let k = key(id);
    let (mut book, v) = host::get::<Ledger>(h, &k).await?;
    let interval = if manual.is_some() { 1 } else { c.interval };
    if !book.due(host::now(), interval) || !on_duty(plan, id, host::now()) {
        return Err(conflict());
    }
    let method = match manual {
        Some(m) => m,
        None if c.automatic && !c.methods.is_empty() => {
            let m = c.methods[book.index % c.methods.len()];
            book.index = book.index.wrapping_add(1);
            m
        }
        None => return Err(conflict()),
    };
    let tasks = model::tasks(method);
    check(h, plan, id, revision).await?;
    let at = host::now();
    let mut e = Entry {
        at,
        method,
        manual: manual.is_some(),
        model: c.model.clone(),
        effort: c.effort,
        version: if method == Method::Fingerprint {
            crate::detector::revision().into()
        } else {
            "v1".into()
        },
        status: "running".into(),
        note: "已认领，等待结果".into(),
        elapsed: 0,
        usage: Usage::default(),
        requests: 0,
    };
    book.entries.retain(|entry| at - entry.at < DAY);
    book.entries.push(e.clone());
    let claim = host::put(h, &k, &book, v).await?;
    let mut outputs = Vec::new();
    let count = tasks.len();
    for task in tasks {
        if cancel.is_cancelled() || check(h, plan, id, revision).await.is_err() {
            e.status = "skipped".into();
            e.note = "排班、授权或执行状态发生变化".into();
            break;
        }
        if outputs.is_empty() {
            e.at = host::now()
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
            let model = c.model.clone();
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
    host::put(h, &k, &book, Some(claim)).await?;
    Ok(e)
}

pub async fn reconcile(h: &HostClient, cancel: &CallCancellation) -> Result<(), PluginFault> {
    let (old, rev) = host::get::<Plan>(h, "plan").await?;
    if !old.config.rotation && !old.config.automatic {
        return Ok(());
    }
    let accounts = host::directory(h).await?;
    let ids = host::eligible(&accounts, &old.config.scope);
    let plan = old.update(old.config.clone(), &ids, host::now());
    let revision = if plan != old {
        Some(host::put(h, "plan", &plan, rev).await?)
    } else {
        rev
    };
    let (mut sync, v) = host::get::<Sync>(h, "sync").await?;
    sync.at = host::now();
    let mut due = vec![];
    if plan.config.automatic && !ids.is_empty() {
        // 游标跨维护轮推进，限制单轮私有状态读取和模型并发。
        let ids = plan.ids();
        let rest = plan.resting(sync.at);
        for _ in 0..ids.len().min(24) {
            let id = &ids[sync.cursor % ids.len()];
            sync.cursor = (sync.cursor + 1) % ids.len();
            if plan.config.rotation && rest.contains_key(id.as_str()) {
                continue;
            }
            let (book, _) = host::get::<Ledger>(h, &key(id)).await?;
            if book.due(sync.at, plan.config.interval) {
                due.push(id.clone())
            }
            if due.len() == 3 {
                break;
            }
        }
    }
    host::put(h, "sync", &sync, v).await?;
    if !due.is_empty() {
        let status = host::availability(h, &due).await?;
        due.retain(|id| status.get(id).is_some_and(|s| s.blocked.is_none()));
    }
    let work = stream::iter(due.into_iter().enumerate())
        .map(|(i, id)| {
            let plan = &plan;
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(i as u64 * 1500)).await;
                inspect(h, plan, revision, &id, None, cancel).await
            }
        })
        .buffer_unordered(3);
    futures_util::pin_mut!(work);
    let mut failure = None;
    while let Some(result) = work.next().await {
        if let Err(e) = result
            && !matches!(e.code, ErrorCode::Conflict | ErrorCode::PermissionDenied)
        {
            failure = Some(e)
        }
    }
    failure.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cooldown_uses_elapsed_time_not_hour_buckets() {
        let at = 11 * HOUR - 60_000;
        let mut book = Ledger {
            entries: vec![Entry {
                at,
                method: Method::Candy,
                manual: false,
                model: "test".into(),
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
        assert!(!book.due(11 * HOUR, 1));
        assert!(!book.due(at + HOUR - 1, 1));
        assert!(book.due(at + HOUR, 1));
        assert!(!book.due(at + HOUR, 2));
        book.entries[0].status = "running".into();
        assert!(!book.due(at + HOUR, 1));
        assert!(book.due(at + HOUR + 120_000, 1));
    }
}
