//! 公开宿主回调的编解码与只读账号目录
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::host::{ClientKey, KeyListRequest, KeyListResult},
    client::HostClient,
};
use serde::{Serialize, de::DeserializeOwned};

pub async fn metadata<I: Serialize, O: DeserializeOwned>(
    host: &HostClient,
    method: &str,
    input: &I,
    payload: Vec<u8>,
) -> Result<(O, Vec<u8>), PluginFault> {
    let reply = host
        .call(
            method,
            serde_json::to_value(input).map_err(|_| invalid())?,
            payload,
        )
        .await
        .map_err(|e| e.into_plugin_fault())?;
    Ok((
        serde_json::from_value(reply.result).map_err(|_| invalid())?,
        reply.payload,
    ))
}

pub fn invalid() -> PluginFault {
    PluginFault::new(ErrorCode::Fault, "宿主返回了无效数据")
}

pub async fn keys(host: &HostClient) -> Result<Vec<ClientKey>, PluginFault> {
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let (page, _): (KeyListResult, _) = metadata(
            host,
            "host.keys.list",
            &KeyListRequest {
                cursor: cursor.clone(),
                limit: 200,
            },
            Vec::new(),
        )
        .await?;
        items.extend(page.keys);
        if page.next_cursor.is_none() {
            return Ok(items);
        }
        if cursor == page.next_cursor || items.len() > 10000 {
            return Err(invalid());
        }
        cursor = page.next_cursor;
    }
}

use crate::policy::{Config, LIMIT, Scope};
use gateway_plugin_sdk::call::{
    data::{AccessQuery, AccountFactsQuery, ClientKeyFactsQuery},
    host::{
        AUTH_LIST, AuthListRequest, AuthListResult, STATE_GET, STATE_PUT, StateGetRequest,
        StateGetResult, StatePutRequest, StatePutResult,
    },
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub async fn get<T: Default + DeserializeOwned>(
    h: &HostClient,
    key: &str,
) -> Result<(T, Option<u64>), PluginFault> {
    let (r, _): (StateGetResult, _) = metadata(
        h,
        STATE_GET,
        &StateGetRequest {
            namespace: "manager".into(),
            key: key.into(),
        },
        vec![],
    )
    .await?;
    match r.record {
        Some(row) if row.schema_version == 2 => Ok((
            serde_json::from_value(row.value).map_err(|_| invalid())?,
            Some(row.version),
        )),
        Some(_) => Err(invalid()),
        None => Ok((T::default(), None)),
    }
}
pub async fn put<T: Serialize>(
    h: &HostClient,
    key: &str,
    value: &T,
    expected_version: Option<u64>,
) -> Result<u64, PluginFault> {
    let (r, _): (StatePutResult, _) = metadata(
        h,
        STATE_PUT,
        &StatePutRequest {
            namespace: "manager".into(),
            key: key.into(),
            value: serde_json::to_value(value).map_err(|_| invalid())?,
            expected_version,
        },
        vec![],
    )
    .await?;
    Ok(r.version)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub groups: Vec<String>,
    pub enabled: bool,
}

pub fn eligible(accounts: &[Account], scope: &Scope) -> BTreeSet<String> {
    accounts
        .iter()
        .filter(|a| a.enabled && scope.includes(&a.id, &a.groups))
        .map(|a| a.id.clone())
        .collect()
}

// auth.list 区分 OAuth 和 API Key，accounts.list 提供分组。只在两次分页完整且一致时发布名单。
pub async fn directory(h: &HostClient) -> Result<Vec<Account>, PluginFault> {
    let mut cursor = None;
    let mut runtime = BTreeMap::new();
    loop {
        // host.auth.* 将请求与响应编码在二进制载荷里，控制参数必须为空对象。
        let query = AuthListRequest {
            provider_id: Some("openai".into()),
            cursor: cursor.clone(),
            limit: 200,
        };
        let reply = h
            .call(
                AUTH_LIST,
                serde_json::json!({}),
                serde_json::to_vec(&query).map_err(|_| invalid())?,
            )
            .await
            .map_err(|e| e.into_plugin_fault())?;
        if reply.result != serde_json::json!({}) {
            return Err(invalid());
        }
        let page: AuthListResult = serde_json::from_slice(&reply.payload).map_err(|_| invalid())?;
        for a in page.accounts {
            if a.provider_id != "openai"
                || runtime
                    .insert(a.account_id, (a.authentication_kind, a.enabled))
                    .is_some()
            {
                return Err(invalid());
            }
        }
        if page.next_cursor.is_none() {
            break;
        }
        if cursor == page.next_cursor || runtime.len() > 10000 {
            return Err(invalid());
        }
        cursor = page.next_cursor;
    }
    let mut accounts = Vec::new();
    cursor = None;
    loop {
        let page = h
            .account_facts(AccountFactsQuery {
                provider_id: Some("openai".into()),
                cursor: cursor.clone(),
                limit: 200,
            })
            .await?;
        for a in page.accounts {
            let (kind, enabled) = runtime.remove(&a.account_id).ok_or_else(invalid)?;
            if a.provider_id != "openai" || enabled != a.enabled {
                return Err(invalid());
            }
            if kind == "oauth" {
                accounts.push(Account {
                    id: a.account_id,
                    name: a
                        .name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(100)
                        .collect(),
                    enabled,
                    groups: a.group_ids,
                });
            }
        }
        if page.next_cursor.is_none() {
            break;
        }
        if cursor == page.next_cursor {
            return Err(invalid());
        }
        cursor = page.next_cursor;
    }
    if !runtime.is_empty() {
        return Err(invalid());
    }
    if accounts.len() > LIMIT {
        return Err(PluginFault::new(ErrorCode::Capacity, "账号目录超过 500 项"));
    }
    accounts.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(accounts)
}

pub async fn authorized(
    h: &HostClient,
    c: &Config,
    ids: &[String],
) -> Result<BTreeSet<String>, PluginFault> {
    if c.key.is_empty() || c.model.is_empty() {
        return Ok(BTreeSet::new());
    }
    let key = h
        .key_facts(ClientKeyFactsQuery {
            client_key_id: c.key.clone(),
        })
        .await?;
    if key.client_key_id != c.key || !key.enabled {
        return Ok(BTreeSet::new());
    }
    let mut allowed = BTreeSet::new();
    for chunk in ids.chunks(200) {
        let result = h
            .check_access(AccessQuery {
                client_key_id: c.key.clone(),
                account_ids: chunk.to_vec(),
                upstream_model: Some(c.model.clone()),
            })
            .await?;
        if result.client_key_id != c.key || result.accounts.len() != chunk.len() {
            return Err(invalid());
        }
        for (id, a) in chunk.iter().zip(result.accounts) {
            if id != &a.account_id {
                return Err(invalid());
            }
            if a.allowed {
                allowed.insert(a.account_id);
            }
        }
    }
    Ok(allowed)
}

// 固定的宿主内部路由，使用插件身份，不接收外部 URL 或管理页请求头。
async fn admin_page<T: DeserializeOwned>(h: &HostClient, uri: String) -> Result<T, PluginFault> {
    admin_json(h, uri, None).await
}

pub async fn update_quotas(
    h: &HostClient,
    ids: &[String],
    settings: &serde_json::Value,
) -> Result<(), PluginFault> {
    let payload = serde_json::json!({"accountIds":ids,"quotaSettings":settings});
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Updated {
        account_ids: Vec<String>,
    }
    let response: Updated =
        admin_json(h, "/api/admin/accounts/batch-update".into(), Some(payload)).await?;
    if response.account_ids.iter().collect::<BTreeSet<_>>() != ids.iter().collect::<BTreeSet<_>>() {
        return Err(invalid());
    }
    Ok(())
}

async fn admin_json<T: DeserializeOwned>(
    h: &HostClient,
    uri: String,
    payload: Option<serde_json::Value>,
) -> Result<T, PluginFault> {
    use gateway_plugin_sdk::{
        call::middleware::{MiddlewareHeader, http::Version},
        client::{HttpBody, HttpFrame, HttpRequest},
    };
    #[derive(Deserialize)]
    struct Envelope<T> {
        code: u16,
        data: T,
    }
    let (method, headers, body) = if let Some(payload) = payload {
        (
            "POST",
            vec![MiddlewareHeader {
                name: "content-type".into(),
                value: b"application/json".to_vec(),
            }],
            HttpBody::from_bytes(serde_json::to_vec(&payload).map_err(|_| invalid())?),
        )
    } else {
        ("GET", vec![], HttpBody::empty())
    };
    let mut response = h
        .dispatch_http(HttpRequest {
            settings: serde_json::Value::Null,
            method: method.into(),
            uri,
            version: Version::Http11,
            headers,
            timeout_ms: Some(if method == "POST" { 15000 } else { 3000 }),
            body,
        })
        .await?;
    if response.status != 200 {
        response.body.close().await?;
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    while let Some(frame) = response.body.read().await? {
        if let HttpFrame::Data(chunk) = frame {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                response.body.close().await?;
                return Err(invalid());
            }
            bytes.extend(chunk);
        }
    }
    let value: Envelope<T> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if value.code != 200 {
        return Err(invalid());
    }
    Ok(value.data)
}

pub async fn group_names(h: &HostClient) -> Result<BTreeMap<String, String>, PluginFault> {
    #[derive(Deserialize)]
    struct Group {
        id: String,
        name: String,
    }
    #[derive(Deserialize)]
    struct Directory {
        items: Vec<Group>,
    }
    let mut names = BTreeMap::new();
    for page in 1..=50 {
        let data: Directory = admin_page(
            h,
            format!("/api/admin/account-groups/options?page={page}&pageSize=100"),
        )
        .await?;
        let last = data.items.len() < 100;
        let before = names.len();
        for item in data.items {
            names.insert(item.id, item.name);
        }
        if last || names.len() == before {
            break;
        }
    }
    Ok(names)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageMeta {
    page: u32,
    total_pages: u32,
    total: usize,
}

pub async fn quota_accounts(h: &HostClient) -> Result<Vec<crate::quota::Account>, PluginFault> {
    #[derive(Deserialize)]
    struct Page {
        items: Vec<crate::quota::Account>,
        page: PageMeta,
    }
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for page in 1..=100 {
        let data: Page = admin_page(
            h,
            format!("/api/admin/accounts?page={page}&pageSize=100&provider=openai"),
        )
        .await?;
        if data.page.page != page {
            return Err(invalid());
        }
        for item in data.items {
            if !seen.insert(item.id.clone()) {
                return Err(invalid());
            }
            if item.is_oauth() {
                result.push(item);
            }
        }
        if result.len() > LIMIT {
            return Err(PluginFault::new(ErrorCode::Capacity, "账号目录超过 500 项"));
        }
        if page >= data.page.total_pages {
            if seen.len() != data.page.total {
                return Err(invalid());
            }
            return Ok(result);
        }
    }
    Err(invalid())
}

#[derive(Serialize)]
pub struct Availability {
    pub scheduled: bool,
    pub blocked: Option<&'static str>,
}

// access.check 只校验访问范围。临时状态不改变排班顺序，巡检认领前另行核验。
pub async fn availability(
    h: &HostClient,
    ids: &[String],
) -> Result<BTreeMap<String, Availability>, PluginFault> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Item {
        id: String,
        enabled: bool,
        status: String,
        schedule_duty: Option<String>,
    }
    #[derive(Deserialize)]
    struct Page {
        items: Vec<Item>,
        page: Meta,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Meta {
        page: u32,
        total_pages: u32,
    }
    let mut missing: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    let mut result = BTreeMap::new();
    for page in 1..=100 {
        if missing.is_empty() {
            break;
        }
        let data: Page = admin_page(
            h,
            format!("/api/admin/accounts?page={page}&pageSize=100&provider=openai"),
        )
        .await?;
        if data.page.page != page {
            return Err(invalid());
        }
        for item in data.items {
            if !missing.remove(item.id.as_str()) {
                continue;
            }
            let blocked = match (
                item.enabled,
                item.status.as_str(),
                item.schedule_duty.as_deref(),
            ) {
                (false, _, _) | (_, "disabled", _) => Some("已停用"),
                (_, "quota_paused", _) => Some("额度暂停"),
                (_, "quota_exhausted", _) => Some("额度耗尽"),
                (_, "rate_limited", _) => Some("限流中"),
                (_, "normal", Some("offDuty")) => Some("宿主休班"),
                (_, "normal", Some("quotaReached")) => Some("班次达限"),
                (_, "normal", Some("onDuty") | None) => None,
                _ => Some("账号异常"),
            };
            result.insert(
                item.id,
                Availability {
                    scheduled: item.schedule_duty.is_some(),
                    blocked,
                },
            );
        }
        if page >= data.page.total_pages {
            break;
        }
    }
    Ok(result)
}
