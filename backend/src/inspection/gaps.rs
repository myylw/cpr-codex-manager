//! 只记录维护实际遇到的阻碍，不生成虚拟巡检，也不参与冷却、预算和题目游标。
//! 进行中的窗口跟随 sync 原子更新，窗口结束才归档。实测结果永远优先。
use super::{
    Entry, RETENTION, key,
    storage::{decode, encode, remove},
    windows::Current,
};
use crate::host;
use gateway_plugin_sdk::{PluginFault, client::HostClient};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cause {
    Rest,
    Quota,
    Rate,
    Host,
    Access,
    Cooldown,
    Budget,
    Missed,
}
impl Cause {
    pub fn blocked(reason: &str) -> Self {
        match reason {
            "额度暂停" | "额度耗尽" => Self::Quota,
            "限流中" => Self::Rate,
            _ => Self::Host,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap(pub i64, pub i64, pub Cause);

#[derive(Default, Serialize, Deserialize)]
pub struct Observations {
    pending: BTreeMap<String, (u64, Gap)>,
    // 只在有归档且最早一条过期时才读取冷账号的记录。
    oldest: BTreeMap<String, i64>,
}
#[derive(Default, Serialize, Deserialize)]
struct Archive {
    data: String,
}
impl Archive {
    async fn load(h: &HostClient, k: &str) -> Result<(Vec<Gap>, Option<u64>), PluginFault> {
        let (log, v) = host::get::<Self>(h, k).await?;
        Ok((
            if v.is_none() {
                Vec::new()
            } else {
                decode(&log.data)?
            },
            v,
        ))
    }
}

fn archive_key(k: &str) -> String {
    format!("g-{k}")
}

impl Observations {
    pub fn observe(
        &mut self,
        cycle: Option<&Current>,
        revision: Option<u64>,
        id: &str,
        cause: Cause,
    ) {
        let (Some(active), Some(rev)) = (cycle, revision) else {
            return;
        };
        let w = active.window;
        let k = key(id);
        // 大名单分批清理，不能用下一轮的观察覆盖一条尚未归档的记录。
        if self.pending.get(&k).is_none_or(|(_, g)| g.1 == w.end) {
            self.pending.insert(k, (rev, Gap(w.start, w.end, cause)));
        }
    }

    pub async fn forget(&mut self, h: &HostClient, k: &str) -> Result<(), PluginFault> {
        self.pending.remove(k);
        let name = archive_key(k);
        if let (_, Some(v)) = host::get::<Archive>(h, &name).await? {
            remove(h, &name, v).await?;
        }
        self.oldest.remove(k);
        Ok(())
    }

    pub async fn sweep(
        &mut self,
        h: &HostClient,
        k: &str,
        now: i64,
        revision: Option<u64>,
        auto: i64,
    ) -> Result<(), PluginFault> {
        let cutoff = now - RETENTION;
        let mut append = None;
        if let Some(&(rev, g)) = self.pending.get(k) {
            if g.1 <= now {
                // 限制可能在同一轮内解除。实际执行后不再归档这条阻碍。
                if g.1 > cutoff && !(g.0..g.1).contains(&auto) {
                    append = Some(g);
                }
                self.pending.remove(k);
            } else if Some(rev) != revision || (g.0..g.1).contains(&auto) {
                self.pending.remove(k);
            }
        }
        if append.is_none() && self.oldest.get(k).is_none_or(|end| *end > cutoff) {
            return Ok(());
        }
        let name = archive_key(k);
        let (mut spans, version) = Archive::load(h, &name).await?;
        spans.retain(|g| g.1 > cutoff);
        if let Some(g) = append
            && spans.last().is_none_or(|last| last.1 < g.1)
        {
            spans.push(g);
        }
        if let Some(g) = spans.first() {
            host::put(
                h,
                &name,
                &Archive {
                    data: encode(&spans)?,
                },
                version,
            )
            .await?;
            self.oldest.insert(k.to_owned(), g.1);
        } else {
            if let Some(v) = version {
                remove(h, &name, v).await?;
            }
            self.oldest.remove(k);
        }
        Ok(())
    }

    pub async fn history(
        &self,
        h: &HostClient,
        id: &str,
        from: i64,
        now: i64,
        rev: Option<u64>,
        entries: &[Entry],
    ) -> Result<Vec<Gap>, PluginFault> {
        let k = key(id);
        let mut gaps = if self.oldest.contains_key(&k) {
            Archive::load(h, &archive_key(&k)).await?.0
        } else {
            Vec::new()
        };
        if let Some(&(r, g)) = self.pending.get(&k)
            && (g.1 <= now || Some(r) == rev)
            && gaps.last().is_none_or(|last| last.1 < g.1)
        {
            gaps.push(g);
        }
        gaps.retain(|g| {
            if g.1 <= from || g.0 > now {
                return false;
            }
            let first = entries.partition_point(|e| e.at < g.0);
            !entries[first..]
                .iter()
                .take_while(|e| e.at < g.1)
                .any(|e| !e.manual)
        });
        Ok(gaps)
    }
}
