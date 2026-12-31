//! 巡检使用 Key 可见的公开模型。账号权限按宿主全局映射后的上游 ID 预检。
use crate::{host, policy::Config};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::{
        data::{AccessQuery, ClientKeyFactsQuery},
        host::{ModelListRequest, ModelListResult},
        services::{Operation, settings},
    },
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub async fn models(h: &HostClient, key: &str) -> Result<BTreeSet<String>, PluginFault> {
    if key.is_empty() || key.len() > 256 {
        return Err(PluginFault::new(ErrorCode::InvalidInput, "缺少执行 Key"));
    }
    let facts = h
        .key_facts(ClientKeyFactsQuery {
            client_key_id: key.into(),
        })
        .await?;
    if facts.client_key_id != key || !facts.enabled {
        return Err(PluginFault::new(
            ErrorCode::PermissionDenied,
            "执行 Key 不可用",
        ));
    }
    let (page, _): (ModelListResult, _) = host::metadata(
        h,
        "host.models.list",
        &ModelListRequest {
            client_key_id: key.into(),
            protocol: "codex".into(),
            client_version: concat!("cpr-codex-manager/", env!("CARGO_PKG_VERSION")).into(),
        },
        vec![],
    )
    .await?;
    Ok(page
        .models
        .into_iter()
        .filter(|m| {
            !m.is_empty() && m.len() <= 256 && m.trim() == m && !m.chars().any(char::is_control)
        })
        .collect())
}

// 仅反序列化映射表，不保存或向管理页传递宿主的其他运行设置。
#[derive(Deserialize, Serialize)]
struct Mappings {
    model_mappings: BTreeMap<String, String>,
}
impl Operation for Mappings {
    const NAME: &'static str = settings::Load::NAME;
    type Input = ();
    type Output = Self;
}
impl Mappings {
    fn resolve(&self, original: &str) -> String {
        let mut current = original;
        let mut seen = BTreeSet::new();
        for _ in 0..20 {
            let Some(next) = self.model_mappings.get(current) else {
                return current.to_owned();
            };
            if !seen.insert(current) || seen.contains(next.as_str()) {
                break;
            }
            current = next;
        }
        original.to_owned()
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Access {
    pub allowed: BTreeSet<String>,
    pub restricted: BTreeSet<String>,
    pub target: Option<String>,
}
async fn permissions(
    h: &HostClient,
    key: &str,
    ids: &[String],
    target: Option<&str>,
) -> Result<BTreeSet<String>, PluginFault> {
    let mut allowed = BTreeSet::new();
    for chunk in ids.chunks(200) {
        let result = h
            .check_access(AccessQuery {
                client_key_id: key.into(),
                account_ids: chunk.to_vec(),
                upstream_model: target.map(str::to_owned),
            })
            .await?;
        if result.client_key_id != key || result.accounts.len() != chunk.len() {
            return Err(host::invalid());
        }
        for (id, a) in chunk.iter().zip(result.accounts) {
            if id != &a.account_id {
                return Err(host::invalid());
            }
            if a.allowed {
                allowed.insert(a.account_id);
            }
        }
    }
    Ok(allowed)
}
pub async fn access(
    h: &HostClient,
    c: &Config,
    ids: &[String],
    explain: bool,
) -> Result<Access, PluginFault> {
    if c.key.is_empty() || c.model.is_empty() || !models(h, &c.key).await?.contains(&c.model) {
        return Ok(Access::default());
    }
    let mappings = h
        .service::<Mappings>(())
        .await
        .map_err(|_| host::invalid())?;
    let target = mappings.resolve(&c.model);
    let allowed = permissions(h, &c.key, ids, Some(&target)).await?;
    let mut restricted = BTreeSet::new();
    if explain && allowed.len() != ids.len() {
        let denied = ids
            .iter()
            .filter(|id| !allowed.contains(*id))
            .cloned()
            .collect::<Vec<_>>();
        restricted = permissions(h, &c.key, &denied, None).await?;
    }
    Ok(Access {
        allowed,
        restricted,
        target: Some(target),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chains_and_cycles_follow_core() {
        let m = Mappings {
            model_mappings: [("team", "next"), ("next", "real"), ("x", "y"), ("y", "x")]
                .map(|(k, v)| (k.into(), v.into()))
                .into(),
        };
        assert_eq!(m.resolve("team"), "real");
        assert_eq!(m.resolve("real"), "real");
        assert_eq!(m.resolve("x"), "x");
    }
}
