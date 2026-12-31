//! 记录按账号压缩。目录只用散列键跟踪，清理不依赖轮休范围或启用状态。
use super::{Ledger, Sync, key};
use crate::{
    host,
    policy::{DAY, HOUR},
};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::host::{
        STATE_DELETE, StateDeleteRequest, StateDeleteResult, StateMigrationChange as Change,
        StateMigrationRequest, StateMigrationResult,
    },
    client::{HostClient, TypedCall, TypedReply},
};
use miniz_oxide::{deflate::compress_to_vec_zlib, inflate::decompress_to_vec_zlib_with_limit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(super) const RETENTION: i64 = 30 * DAY;
const SWEEP: usize = 24;

pub(super) fn encode<T: Serialize>(value: &T) -> Result<String, PluginFault> {
    let bytes = serde_json::to_vec(value).map_err(|_| host::invalid())?;
    if bytes.len() > 1024 * 1024 {
        return Err(host::invalid());
    }
    Ok(BASE64_STANDARD.encode(compress_to_vec_zlib(&bytes, 6)))
}
pub(super) fn decode<T: serde::de::DeserializeOwned>(data: &str) -> Result<T, PluginFault> {
    let bytes = BASE64_STANDARD.decode(data).map_err(|_| host::invalid())?;
    let json =
        decompress_to_vec_zlib_with_limit(&bytes, 1024 * 1024).map_err(|_| host::invalid())?;
    serde_json::from_slice(&json).map_err(|_| host::invalid())
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Packed {
    first: i64,
    pub(super) last: i64,
    running: bool,
    #[serde(default)]
    last_auto: Option<i64>,
    data: String,
}
impl Packed {
    pub fn pack(book: &Ledger) -> Result<Self, PluginFault> {
        let last = book.entries.last().ok_or_else(host::invalid)?;
        Ok(Self {
            first: book.entries[0].at,
            last: last.at,
            last_auto: Some(Self::latest_auto(book)),
            running: last.status == "running",
            data: encode(book)?,
        })
    }
    pub fn unpack(&self) -> Result<Ledger, PluginFault> {
        decode(&self.data)
    }
    fn latest_auto(book: &Ledger) -> i64 {
        book.entries
            .iter()
            .rev()
            .find(|e| !e.manual)
            .map_or(0, |e| e.at)
    }
    pub fn timing(&self) -> Result<super::windows::Timing, PluginFault> {
        if self.last == 0 {
            return Ok(Default::default());
        }
        Ok(super::windows::Timing {
            ready: self.last + HOUR + if self.running { 120_000 } else { 0 },
            automatic: match self.last_auto {
                Some(at) => at,
                None => Self::latest_auto(&self.unpack()?),
            },
        })
    }
    pub fn due(&self, now: i64, interval: u8) -> bool {
        // 认领后进程中断时，额外覆盖父调用可能仍在执行的两分钟。
        now - self.last
            >= HOUR * i64::from(interval.max(1)) + if self.running { 120_000 } else { 0 }
    }
}

pub(super) async fn read(h: &HostClient, k: &str) -> Result<(Ledger, Option<u64>), PluginFault> {
    let (data, v) = host::get::<Packed>(h, k).await?;
    let book = if v.is_some() {
        data.unpack()?
    } else {
        Ledger::default()
    };
    Ok((book, v))
}

pub(super) async fn remove(h: &HostClient, k: &str, version: u64) -> Result<(), PluginFault> {
    let (r, _): (StateDeleteResult, _) = host::metadata(
        h,
        STATE_DELETE,
        &StateDeleteRequest {
            namespace: "manager".into(),
            key: k.into(),
            expected_version: version,
        },
        vec![],
    )
    .await?;
    if !r.deleted {
        return Err(host::invalid());
    }
    Ok(())
}

// 升级时宿主逐批提供所有旧键，包含已经从排班消失的账号。目录不完整时中止整批迁移。
pub async fn migrate(
    call: TypedCall<StateMigrationRequest>,
) -> Result<TypedReply<StateMigrationResult>, PluginFault> {
    let req = call.request;
    if req.namespace != "manager" || (req.from_schema_version, req.to_schema_version) != (1, 2) {
        return Err(PluginFault::new(
            ErrorCode::Rejected,
            "不支持的状态迁移版本",
        ));
    }
    let known: BTreeSet<_> = host::directory(&call.host)
        .await?
        .iter()
        .map(|a| key(&a.id))
        .collect();
    let cutoff = host::now() - RETENTION;
    let mut changes = Vec::new();
    for record in req.records {
        let k = record.key;
        changes.push(if k.starts_with("a-") {
            let mut book: Ledger =
                serde_json::from_value(record.value).map_err(|_| host::invalid())?;
            book.entries.retain(|e| e.at > cutoff);
            if !known.contains(&k) || book.entries.is_empty() {
                Change::Delete { key: k }
            } else {
                Change::Replace {
                    key: k,
                    value: serde_json::to_value(Packed::pack(&book)?)
                        .map_err(|_| host::invalid())?,
                }
            }
        } else if k == "sync" {
            let mut sync: Sync =
                serde_json::from_value(record.value).map_err(|_| host::invalid())?;
            sync.known = known.clone();
            Change::Replace {
                key: k,
                value: serde_json::to_value(sync).map_err(|_| host::invalid())?,
            }
        } else {
            Change::Keep { key: k }
        });
    }
    Ok(TypedReply::new(StateMigrationResult { changes }))
}

// 手动检测可以早于首次维护。落盘前登记，保证即使马上被移出范围也能回收。
pub(super) async fn track(h: &HostClient, k: &str) -> Result<(), PluginFault> {
    let (mut sync, v) = host::get::<Sync>(h, "sync").await?;
    if sync.known.insert(k.to_owned()) {
        host::put(h, "sync", &sync, v).await?;
    }
    Ok(())
}

pub(super) async fn sweep(
    h: &HostClient,
    sync: &mut Sync,
    accounts: &[host::Account],
    revision: Option<u64>,
) -> Result<(), PluginFault> {
    let live: BTreeSet<_> = accounts.iter().map(|a| key(&a.id)).collect();
    for k in sync.known.difference(&live) {
        sync.observations.forget(h, k).await?;
        let (_, v) = host::get::<serde_json::Value>(h, k).await?;
        if let Some(v) = v {
            remove(h, k, v).await?;
        }
    }
    sync.known = live;
    let cutoff = sync.at - RETENTION;
    // 先读取外层时间戳，只有跨过保留边界的账本才解压。不要干扰进行中的认领。
    for k in sync
        .known
        .iter()
        .cycle()
        .skip(sync.sweep % sync.known.len().max(1))
        .take(SWEEP.min(sync.known.len()))
    {
        sync.sweep = (sync.sweep + 1) % sync.known.len();
        let (record, version) = host::get::<Packed>(h, k).await?;
        sync.observations
            .sweep(h, k, sync.at, revision, record.timing()?.automatic)
            .await?;
        let Some(v) = version else { continue };
        if record.first > cutoff || (record.running && sync.at - record.last <= 120_000) {
            continue;
        }
        let mut book = record.unpack()?;
        book.entries.retain(|e| e.at > cutoff);
        let result = if book.entries.is_empty() {
            remove(h, k, v).await
        } else {
            host::put(h, k, &Packed::pack(&book)?, Some(v))
                .await
                .map(|_| ())
        };
        // 同一时间的新认领已经按更新的时间裁剪过历史。
        if let Err(e) = result
            && e.code != ErrorCode::Conflict
        {
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        inspection::{Entry, History},
        model::{Method, Usage},
    };
    use rand::{Rng, SeedableRng, rngs::StdRng};

    #[test]
    fn dense_gap_history_fits_state_and_page_limits_even_with_manual_samples() {
        use crate::inspection::gaps::{Cause, Gap};
        let end = 1_800_000_000_000i64;
        let spans = (1..=720)
            .rev()
            .map(|i| {
                let a = end - i * HOUR;
                Gap(
                    a,
                    a + HOUR,
                    if i % 3 == 0 {
                        Cause::Cooldown
                    } else {
                        Cause::Quota
                    },
                )
            })
            .collect::<Vec<_>>();
        let packed = encode(&spans).unwrap();
        assert_eq!(decode::<Vec<Gap>>(&packed).unwrap(), spans);
        assert!(packed.len() < 8192);
        let mut page = History::new(end);
        for i in 0..10 {
            let id = format!("account-{i}");
            page.gaps.insert(id.clone(), spans.clone());
            page.entries.insert(
                id,
                spans
                    .iter()
                    .map(|g| super::super::Sample {
                        window: None,
                        at: g.0,
                        method: Method::Fingerprint,
                        status: "unknown".into(),
                        elapsed: 120000,
                    })
                    .collect(),
            );
        }
        assert!(serde_json::to_vec(&page).unwrap().len() < 1024 * 1024);
    }
    #[test]
    fn thirty_days_of_hourly_samples_fit_the_state_and_management_budgets() {
        let mut rng = StdRng::seed_from_u64(923);
        let mut book = Ledger::default();
        let mut at = 1_800_000_000_000;
        for i in 0..720 {
            at += HOUR + rng.random_range(0..2000);
            book.entries.push(Entry {
                at,
                method: if i % 2 == 0 {
                    Method::Ding
                } else {
                    Method::Candy
                },
                manual: false,
                window: Some((at.div_euclid(HOUR) * HOUR, 1)),
                replacement: false,
                model: "gpt-5.5".into(),
                key_id: Some("fixture-key".into()),
                mapped_model: Some("gpt-5.5".into()),
                effort: None,
                version: "v1".into(),
                status: if i % 13 == 0 { "error" } else { "pass" }.into(),
                note: if i % 13 == 0 {
                    "模型未在时限内完成回答"
                } else {
                    "符合预期值 21"
                }
                .into(),
                elapsed: rng.random_range(100..60000),
                usage: Usage {
                    input_tokens: Some(rng.random_range(80..1000)),
                    output_tokens: Some(rng.random_range(1..500)),
                    reasoning_tokens: Some(rng.random_range(1..400)),
                },
                requests: 1,
            });
        }
        let packed = Packed::pack(&book).unwrap();
        let size = serde_json::to_vec(&packed).unwrap().len();
        assert!(
            size * 500 + 512 * 1024 < 16 * 1024 * 1024,
            "{size} bytes/account"
        );
        let mut history = History::new(at);
        for i in 0..10 {
            history.add(
                format!("account-{i}"),
                packed.unpack().unwrap().entries,
                true,
            );
        }
        assert!(serde_json::to_vec(&history).unwrap().len() < 1024 * 1024);
    }
}
