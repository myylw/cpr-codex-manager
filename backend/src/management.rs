use crate::{
    host::{self, Account},
    inspection::{self, Origin, Sync, comparison, forecast},
    model::Method,
    policy::{Config, DAY, LIMIT, Plan},
};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::management::{
        ManagementPage, ManagementRegistration, ManagementRequest, ManagementResource,
        ManagementResponse, ManagementRoute,
    },
    client::{TypedCall, TypedReply},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
const JSON: &str = "application/json";
pub fn registration() -> ManagementRegistration {
    ManagementRegistration {
        routes: [
            ("GET", "overview"),
            ("GET", "quotas"),
            ("POST", "models"),
            ("POST", "quota-apply"),
            ("POST", "preview"),
            ("POST", "save"),
            ("POST", "history"),
            ("POST", "inspect"),
            ("GET", "comparison"),
            ("POST", "compare-preview"),
            ("POST", "compare-start"),
            ("POST", "compare-stop"),
        ]
        .into_iter()
        .map(|(method, path)| ManagementRoute {
            method: method.into(),
            path: path.into(),
            request_content_types: if method == "POST" {
                vec![JSON.into()]
            } else {
                vec![]
            },
            response_content_types: vec![JSON.into()],
        })
        .collect(),
        resources: ["web/index.html", "web/app.js", "web/app.css"]
            .into_iter()
            .map(|p| ManagementResource {
                path: p.into(),
                public: false,
            })
            .collect(),
        pages: vec![ManagementPage {
            id: "manager".into(),
            title: "Codex 账号管家".into(),
            description: Some("安排账号轮休，查看巡检记录与同题横评结果".into()),
            entry: "web/index.html".into(),
            icon: None,
        }],
        callbacks: vec![],
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    revision: Option<u64>,
    config: Config,
    ids: BTreeSet<String>,
    #[serde(default)]
    add: usize,
    #[serde(default)]
    omit: Option<String>,
    #[serde(rename = "forecastPage")]
    forecast_page: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manual {
    revision: u64,
    id: String,
    method: Method,
}
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum HistoryQuery {
    Legacy(Vec<String>),
    Range {
        ids: BTreeSet<String>,
        days: u8,
        method: Option<Method>,
        #[serde(default)]
        same: bool,
        #[serde(default)]
        windows: bool,
    },
    Detail {
        id: String,
        start: i64,
        end: i64,
    },
}
fn bad() -> PluginFault {
    PluginFault::new(ErrorCode::InvalidInput, "输入无效")
}
fn conflict() -> PluginFault {
    PluginFault::new(ErrorCode::Conflict, "名单或配置已更新")
}
fn read<T: DeserializeOwned>(b: &[u8]) -> Result<T, PluginFault> {
    serde_json::from_slice(b).map_err(|_| bad())
}

fn simulate(
    old: &Plan,
    accounts: &[Account],
    d: &Draft,
    at: i64,
) -> Result<(Plan, BTreeSet<String>), PluginFault> {
    if !d.config.valid() || d.add > 100 {
        return Err(bad());
    }
    let real = host::eligible(accounts, &d.config.scope);
    let mut ids = real.clone();
    if let Some(id) = &d.omit {
        ids.remove(id);
    }
    for i in 1..=d.add {
        ids.insert(format!("+模拟账号 {i}"));
    }
    if ids.len() > LIMIT {
        return Err(bad());
    }
    Ok((old.update(d.config.clone(), &ids, at), real))
}

async fn route(call: &TypedCall<ManagementRequest>) -> Result<Value, PluginFault> {
    let h = &call.host;
    if !call.request.query.is_empty() {
        return Err(bad());
    }
    match (call.request.method.as_str(), call.request.path.as_str()) {
        ("POST", "models") => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Query {
                key: String,
            }
            let q: Query = read(&call.payload)?;
            return Ok(json!(crate::catalog::models(h, &q.key).await?));
        }
        ("GET", "quotas") => return crate::quota::list(h).await,
        ("POST", "quota-apply") => return crate::quota::apply(h, read(&call.payload)?).await,
        _ => {}
    }
    let (old, rev) = host::get::<Plan>(h, "plan").await?;
    match (call.request.method.as_str(), call.request.path.as_str()) {
        ("GET", "overview") => {
            let accounts = host::directory(h).await?;
            let keys = host::keys(h).await?;
            let enabled = accounts
                .iter()
                .filter(|a| a.enabled)
                .map(|a| a.id.clone())
                .collect::<Vec<_>>();
            let availability = match host::availability(h, &enabled).await {
                Ok(data) => Some(data),
                Err(e) if e.code == ErrorCode::Cancelled => return Err(e),
                Err(_) => None,
            };
            let groups = match host::group_names(h).await {
                Ok(groups) => groups,
                Err(e) if e.code == ErrorCode::Cancelled => return Err(e),
                // 分组名查询失败仍可用 SDK 的分组 ID 管理排班。
                Err(_) => BTreeMap::new(),
            };
            let current_plan = old.clone();
            let current = tokio::task::spawn_blocking(move || current_plan.preview(host::now()))
                .await
                .map_err(|_| host::invalid())?;
            let (sync, _) = host::get::<Sync>(h, "sync").await?;
            let budget = inspection::budget::view(h).await?;
            let questions=Method::LIGHT.map(|method|{
                let (prompt,expected)=crate::model::question(method);
                json!({"method":method,"version":method.version(),"context":method.instructions(),"prompt":prompt,"expected":expected})
            });
            Ok(
                json!({"budget":budget,"questions":questions,"revision":rev,"config":old.config,"accounts":accounts,"availability":availability,"groups":groups,"keys":keys,"sync":sync.at,"current":current}),
            )
        }
        ("POST", "preview" | "save") => {
            let d: Draft = read(&call.payload)?;
            if d.revision != rev {
                return Err(conflict());
            }
            let save = call.request.path == "save";
            if save && (d.add != 0 || d.omit.is_some()) {
                return Err(bad());
            }
            let accounts = host::directory(h).await?;
            let at = host::now();
            let (plan, real) = simulate(&old, &accounts, &d, at)?;
            let auth = crate::catalog::access(
                h,
                &d.config,
                &real.iter().cloned().collect::<Vec<_>>(),
                !save,
            )
            .await;
            if save {
                if real != d.ids {
                    return Err(conflict());
                }
                // 关闭自动巡检时允许保留暂时离线的旧设置；新选择须能通过目录核对。
                let changed = d.config.key != old.config.key || d.config.model != old.config.model;
                if d.config.automatic
                    || (changed && !d.config.key.is_empty() && !d.config.model.is_empty())
                {
                    let access = auth?;
                    if access.target.is_none() || (!real.is_empty() && access.allowed.is_empty()) {
                        return Err(PluginFault::new(
                            ErrorCode::PermissionDenied,
                            "巡检范围未授权",
                        ));
                    }
                }
                if plan == old && rev.is_some() {
                    return Ok(json!({"revision":rev}));
                }
                let revision = host::put(h, "plan", &plan, rev).await?;
                Ok(json!({"revision":revision}))
            } else {
                let inputs = if let (Some(page), Ok(a)) = (d.forecast_page, &auth)
                    && d.config.inspection_mode != crate::policy::InspectionMode::Interval
                    && !d.config.methods.is_empty()
                    && !a.allowed.is_empty()
                {
                    let saved = if plan == old { rev } else { None };
                    Some(forecast::load(h, &plan, &a.allowed, page, saved).await?)
                } else {
                    None
                };
                // 大名单的时间线计算不能占用 SDK 的异步会话线程。
                tokio::task::spawn_blocking(move||{
                let active = plan.preview(at);
                let forecast=inputs.map(|data|forecast::project(&plan,at,data));
                let styles = [4, 8, 12].map(|hours| {
                    let mut c = plan.config.clone();
                    c.hours = hours;
                    c.minimum = None;
                    let p = old
                        .update(c, &plan.rows.keys().cloned().collect(), at)
                        .preview(at);
                    json!({"low":p.low,"high":p.high,"duration":p.duration})
                });
                Ok(
                    json!({"forecast":forecast,"preview":active,"ids":real,"authorized":auth.as_ref().ok().map(|a|&a.allowed),"access":auth.ok(),"styles":styles,"accounts":accounts}),
                )
                }).await.map_err(|_|host::invalid())?
            }
        }
        ("POST", "history") => {
            let now = host::now();
            match read(&call.payload)? {
                HistoryQuery::Legacy(ids) if ids.len() <= 20 => {
                    let mut data = BTreeMap::new();
                    for id in ids {
                        if old.rows.contains_key(&id) {
                            data.insert(
                                id.clone(),
                                inspection::history(h, &id, now - DAY, now, now).await?,
                            );
                        }
                    }
                    Ok(json!({"at":now,"entries":data}))
                }
                HistoryQuery::Range {
                    ids,
                    days,
                    method,
                    same,
                    windows,
                } if ids.len() <= 10 && matches!(days, 1 | 2 | 7 | 14 | 30) => {
                    let target = if same {
                        if !windows && method.is_none() {
                            return Err(bad());
                        }
                        Some(
                            crate::catalog::access(h, &old.config, &[], false)
                                .await?
                                .target
                                .ok_or_else(bad)?,
                        )
                    } else {
                        None
                    };
                    let mut data = inspection::History::new(now);
                    // 筛选题型或条件时，空格不代表整轮未执行，不能把未命中筛选当作缺测。
                    let observations = if !windows && method.is_none() && !same {
                        Some(host::get::<Sync>(h, "sync").await?.0.observations)
                    } else {
                        None
                    };
                    let from = now - i64::from(days) * DAY;
                    for id in ids {
                        if old.rows.contains_key(&id) {
                            let mut entries =
                                inspection::history(h, &id, now - 30 * DAY, now, now).await?;
                            if let Some(e) = entries.last() {
                                data.last.insert(id.clone(), e.at);
                            }
                            if let Some(obs) = &observations {
                                let gaps = obs.history(h, &id, from, now, rev, &entries).await?;
                                if !gaps.is_empty() {
                                    data.gaps.insert(id.clone(), gaps);
                                }
                            }
                            inspection::filter(
                                &mut entries,
                                method,
                                &old.config,
                                target.as_deref(),
                            );
                            if let Some(e) = entries.iter().rev().find(|e| {
                                matches!(e.status.as_str(), "pass" | "miss")
                                    && (!windows || e.window.is_some())
                            }) {
                                data.latest.insert(id.clone(), (e.at, e.status.clone()));
                            }
                            entries.retain(|e| e.at > from);
                            data.add(id, entries, windows);
                        }
                    }
                    Ok(json!(data))
                }
                HistoryQuery::Detail { id, start, end }
                    if old.rows.contains_key(&id)
                        && end > start
                        && end.saturating_sub(start) <= DAY =>
                {
                    Ok(json!(inspection::history(h, &id, start, end, now).await?))
                }
                _ => Err(bad()),
            }
        }
        ("GET", "comparison") => Ok(json!(comparison::view(h, rev).await?)),
        ("POST", "compare-preview" | "compare-start") => Ok(json!(
            comparison::prepare(
                h,
                &old,
                rev,
                read(&call.payload)?,
                call.request.path == "compare-start"
            )
            .await?
        )),
        ("POST", "compare-stop") => {
            Ok(json!(comparison::stop(h, rev, read(&call.payload)?).await?))
        }
        ("POST", "inspect") => {
            let m: Manual = read(&call.payload)?;
            if rev != Some(m.revision) || !old.rows.contains_key(&m.id) {
                return Err(conflict());
            }
            if !host::eligible(&host::directory(h).await?, &old.config.scope).contains(&m.id) {
                return Err(conflict());
            }
            let status = host::availability(h, std::slice::from_ref(&m.id)).await?;
            if status.get(&m.id).is_none_or(|s| s.blocked.is_some()) {
                return Err(conflict());
            }
            let e = inspection::inspect(
                h,
                &old,
                rev,
                &m.id,
                Origin::Manual(m.method),
                None,
                &call.cancellation,
            )
            .await?;
            Ok(json!(e))
        }
        _ => Err(bad()),
    }
}
pub async fn handle(
    call: TypedCall<ManagementRequest>,
) -> Result<TypedReply<ManagementResponse>, PluginFault> {
    let (status, body) = match route(&call).await {
        Ok(v) => (200, v),
        Err(e) => {
            let (code, msg) = match e.code {
                ErrorCode::Cancelled => return Err(e),
                ErrorCode::PermissionDenied => {
                    (403, "请确认执行 Key 已启用，并有权访问所选账号和模型")
                }
                _ if call.request.path == "models" => (
                    502,
                    "无法读取该 Key 的模型目录，请在 CPR 核实账号模型缓存后重试",
                ),
                ErrorCode::InvalidInput if call.request.path.starts_with("compare-") => (
                    400,
                    "请选择 1 至 50 个账号和一道轻量题。下轮同题需要先开启自动巡检",
                ),
                ErrorCode::Conflict if call.request.path.starts_with("compare-") => {
                    (409, "已有横评、无人可测或配置已变化，请刷新后重新预览")
                }
                ErrorCode::InvalidInput if call.request.path == "quota-apply" => {
                    (400, "请勾选账号并设置 1 至 100 的整数百分比或解除上限")
                }
                ErrorCode::Conflict if call.request.path == "quota-apply" => {
                    (409, "账号或额度设置已变化，本次未写入，请刷新后重新选择")
                }
                ErrorCode::InvalidInput => (
                    400,
                    "请检查休息时长、值班人数、巡检间隔、每日上限、模型和检测方法",
                ),
                ErrorCode::Conflict if call.request.path == "inspect" => (
                    409,
                    "宿主限制、休息、冷却或名单变更，暂时不能巡检，请刷新后查看",
                ),
                ErrorCode::Conflict => (409, "名单或配置已变化，请刷新并重新预览"),
                ErrorCode::Rejected if call.request.path == "inspect" => {
                    (429, "今日巡检预算不足，轻量题需 1 次，完整指纹需 3 次")
                }
                ErrorCode::Capacity => (
                    413,
                    "目录或状态超出容量，首版支持最多 500 个 OpenAI OAuth 账号",
                ),
                _ => (502, "无法确认宿主数据或执行结果，请刷新后查看"),
            };
            (code, json!({"error":{"message":msg}}))
        }
    };
    Ok(TypedReply::new(ManagementResponse {
        status,
        content_type: JSON.into(),
        headers: vec![],
    })
    .with_payload(serde_json::to_vec(&body).map_err(|_| host::invalid())?))
}
