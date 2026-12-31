//! 快捷工具仅操作宿主的通用额度桶。批量接口会替换整张映射，不能把 UI 差量直接发给宿主。
use crate::{host, policy::LIMIT};
use gateway_plugin_sdk::{ErrorCode, PluginFault, client::HostClient};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const SHORT: &str = "codex:18000s";
pub const WEEK: &str = "codex:604800s";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    name: String,
    enabled: bool,
    provider: String,
    authentication_kind: String,
    groups: Vec<Group>,
    capabilities: Capabilities,
    quota: Quota,
    quota_settings: Value,
}
#[derive(Deserialize)]
struct Group {
    id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    quota_settings_supported: bool,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    #[serde(default)]
    windows: Vec<Window>,
    pub rate_limited_until: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    key: String,
    account_wide: bool,
    used_percent: Option<f64>,
    reset_at: Option<String>,
    #[serde(default)]
    stale: bool,
}
impl Quota {
    pub fn bucket(&self, settings: &Value, key: &str) -> Option<Value> {
        let window = self.windows.iter().find(|w| w.key == key);
        let existing = settings.get(key);
        if !window.map_or(existing.is_some(), |w| w.account_wide) {
            return None;
        }
        Some(json!({
            "limit":existing.and_then(|v|v.get("limitPercent")),
            "used":window.and_then(|w|w.used_percent),
            "resetAt":window.and_then(|w|w.reset_at.as_deref()),
            "stale":window.is_some_and(|w|w.stale)
        }))
    }
}

#[derive(Deserialize, Copy, Clone)]
#[serde(rename_all = "camelCase")]
enum Edit {
    Keep,
    Clear,
    Set(u8),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    targets: BTreeMap<String, String>,
    short: Edit,
    week: Edit,
}

impl Account {
    pub fn is_oauth(&self) -> bool {
        self.provider == "openai" && self.authentication_kind == "oauth"
    }

    fn bucket(&self, key: &str) -> Option<Value> {
        if !self.capabilities.quota_settings_supported {
            return None;
        }
        self.quota.bucket(&self.quota_settings, key)
    }

    fn view(&self) -> Value {
        let groups = self.groups.iter().map(|g| &g.id).collect::<Vec<_>>();
        let short = self.bucket(SHORT);
        let week = self.bucket(WEEK);
        // 监测数值变化不改变设置版本。预热、其他窗口、启停及分组变化均需重新预览。
        let mut snapshot = json!([
            self.id,
            self.name,
            self.enabled,
            groups,
            short.is_some(),
            week.is_some(),
            self.quota_settings
        ]);
        snapshot.sort_all_objects();
        let stamp = format!("{:x}", Sha256::digest(snapshot.to_string()));
        json!({"id":self.id,"name":self.name,"enabled":self.enabled,"groups":groups,"short":short,"week":week,"stamp":stamp})
    }

    fn adjusted(&self, d: &Draft) -> Result<Value, PluginFault> {
        let mut settings = self.quota_settings.clone();
        let buckets = settings.as_object_mut().ok_or_else(host::invalid)?;
        for (key, edit) in [(SHORT, d.short), (WEEK, d.week)] {
            if self.bucket(key).is_none() {
                continue;
            }
            let limit = match edit {
                Edit::Keep => continue,
                Edit::Set(n) => json!(n),
                Edit::Clear => Value::Null,
            };
            if buckets
                .get(key)
                .and_then(|v| v.get("limitPercent"))
                .unwrap_or(&Value::Null)
                == &limit
            {
                continue;
            }
            let bucket = buckets.entry(key).or_insert_with(|| json!({"warmup":null}));
            let fields = bucket.as_object_mut().ok_or_else(host::invalid)?;
            fields.insert("limitPercent".into(), limit);
            if fields.values().all(Value::is_null) {
                buckets.remove(key);
            }
        }
        Ok(settings)
    }
}
pub async fn list(h: &HostClient) -> Result<Value, PluginFault> {
    let accounts = host::quota_accounts(h).await?;
    Ok(Value::Array(accounts.iter().map(Account::view).collect()))
}

fn batches(
    accounts: Vec<Account>,
    d: &Draft,
) -> Result<BTreeMap<String, Vec<String>>, PluginFault> {
    if d.targets.is_empty()
        || d.targets.len() > LIMIT
        || matches!((d.short, d.week), (Edit::Keep, Edit::Keep))
        || [d.short, d.week]
            .iter()
            .any(|e| matches!(e,Edit::Set(n) if !(1..=100).contains(n)))
    {
        return Err(PluginFault::new(ErrorCode::InvalidInput, "无效的额度上限"));
    }
    let mut batches = BTreeMap::<String, Vec<String>>::new();
    let mut checked = 0;
    for a in accounts {
        let Some(stamp) = d.targets.get(&a.id) else {
            continue;
        };
        if !a.enabled || !a.is_oauth() || a.view()["stamp"] != *stamp {
            break;
        }
        checked += 1;
        let mut settings = a.adjusted(d)?;
        if settings != a.quota_settings {
            settings.sort_all_objects();
            batches.entry(settings.to_string()).or_default().push(a.id);
        }
    }
    if checked != d.targets.len() {
        return Err(PluginFault::new(ErrorCode::Conflict, "额度预览已变化"));
    }
    Ok(batches)
}

pub async fn apply(h: &HostClient, d: Draft) -> Result<Value, PluginFault> {
    let groups = batches(host::quota_accounts(h).await?, &d)?;
    let mut applied = Vec::new();
    let mut unconfirmed = Vec::new();
    // 相同的完整配置才能合并为一次提交。不同批次之间没有跨事务原子性。
    for (json, ids) in groups {
        let settings = serde_json::from_str(&json).map_err(|_| host::invalid())?;
        match host::update_quotas(h, &ids, &settings).await {
            Ok(()) => applied.extend(ids),
            Err(e) if e.code == ErrorCode::Cancelled => return Err(e),
            Err(_) => unconfirmed.extend(ids),
        }
    }
    Ok(json!({"applied":applied,"unconfirmed":unconfirmed}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn account(id: &str, weekly: u8) -> Account {
        serde_json::from_value(json!({"id":id,"name":id,"provider":"openai","authenticationKind":"oauth","groups":[],"enabled":true,
        "capabilities":{"quotaSettingsSupported":true},"quota":{"windows":[
            {"key":SHORT,"accountWide":true,"usedPercent":60},{"key":WEEK,"accountWide":true,"usedPercent":40}]},
        "quotaSettings":{SHORT:{"limitPercent":80,"warmup":{"model":"original"}},WEEK:{"limitPercent":weekly,"warmup":null},"another":{"limitPercent":50,"warmup":null}}})).unwrap()
    }
    fn draft(accounts: &[Account]) -> Draft {
        Draft {
            targets: accounts
                .iter()
                .map(|a| (a.id.clone(), a.view()["stamp"].as_str().unwrap().to_owned()))
                .collect(),
            short: Edit::Set(90),
            week: Edit::Keep,
        }
    }
    #[test]
    fn group_only_identical_results_preserving_warmup_and_unrelated_limits() {
        let accounts = vec![account("a", 92), account("b", 92), account("c", 96)];
        let d = draft(&accounts);
        let grouped = batches(accounts, &d).unwrap();
        assert_eq!(grouped.len(), 2);
        for (s, ids) in grouped {
            let v: Value = serde_json::from_str(&s).unwrap();
            assert_eq!(v[SHORT]["limitPercent"], 90);
            assert_eq!(v[SHORT]["warmup"]["model"], "original");
            assert_eq!(
                v[WEEK]["limitPercent"],
                if ids.len() == 2 { 92 } else { 96 }
            );
            assert_eq!(v["another"]["limitPercent"], 50);
        }
    }
    #[test]
    fn clear_only_the_limit_and_skip_absent_or_special_buckets() {
        let mut a = account("a", 81);
        let mut d = draft(std::slice::from_ref(&a));
        d.short = Edit::Clear;
        d.week = Edit::Clear;
        let v = a.adjusted(&d).unwrap();
        assert!(v.get(WEEK).is_none());
        assert!(v[SHORT]["limitPercent"].is_null());
        assert_eq!(v[SHORT]["warmup"]["model"], "original");
        a.quota.windows[0].account_wide = false;
        a.quota.windows.pop();
        a.quota_settings.as_object_mut().unwrap().remove(WEEK);
        d.week = Edit::Set(73);
        assert_eq!(a.adjusted(&d).unwrap(), a.quota_settings);
    }
    #[test]
    fn stale_preview_removed_disabled_and_out_of_bounds_never_submit() {
        let mut d = draft(&[account("a", 81)]);
        let mut off = account("a", 81);
        off.enabled = false;
        for data in [vec![], vec![off], vec![account("a", 82)]] {
            assert_eq!(batches(data, &d).unwrap_err().code, ErrorCode::Conflict);
        }
        for edit in [Edit::Set(0), Edit::Set(101), Edit::Keep] {
            d.short = edit;
            assert_eq!(
                batches(vec![account("a", 81)], &d).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
    }
}
