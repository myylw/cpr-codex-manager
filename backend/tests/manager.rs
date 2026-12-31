//! 通过真正的 SDK 握手、调度、管理和维护 RPC 验证插件，全程不访问上游。
mod support;
use gateway_plugin_sdk::{
    ErrorCode, PluginFault, Stage,
    call::{
        host::ModelEventBatch,
        model::{CanonicalEvent, ExecutionEvent, FinishReason},
    },
};
use serde_json::{Value, json};
use std::collections::HashMap;
use support::{CallbackReply, Peer, result};
#[derive(Default)]
struct Fake {
    state: HashMap<String, (u64, Value)>,
    ids: Vec<String>,
    requests: Vec<Value>,
    closes: usize,
    deny: bool,
    hidden: bool,
    alias: bool,
    read_group: bool,
    account_page: bool,
    status: Option<&'static str>,
    duty: Option<&'static str>,
    disabled: bool,
    groups_unavailable: bool,
    conflict: bool,
}
impl Fake {
    fn serve(&mut self, m: &str, p: &Value, b: &[u8]) -> CallbackReply {
        let key = p["key"].as_str().unwrap_or_default().to_owned();
        let query: Value = serde_json::from_slice(b).unwrap_or_default();
        let payload = |v: Value| Ok((json!({}), serde_json::to_vec(&v).unwrap()));
        let empty = |v: Value| Ok((v, vec![]));
        match m {
            "host.state.get" => empty(
                json!({"record":self.state.get(&key).map(|(v,x)|json!({"value":x,"schema_version":2,"version":v}))}),
            ),
            "host.state.delete" => {
                let old = self.state.get(&key).map(|(v, _)| *v);
                if old.is_none() || p["expected_version"] != json!(old) || self.conflict {
                    return Err(PluginFault::new(ErrorCode::Conflict, "模拟删除冲突"));
                }
                self.state.remove(&key);
                empty(json!({"deleted":true}))
            }
            "host.state.put" => {
                let old = self.state.get(&key).map(|(v, _)| *v);
                if p["expected_version"] != json!(old) || (self.conflict && key.starts_with("a-")) {
                    return Err(PluginFault::new(ErrorCode::Conflict, "模拟冲突"));
                }
                let v = old.unwrap_or_default() + 1;
                self.state.insert(key, (v, p["value"].clone()));
                empty(json!({"version":v}))
            }
            "host.http.dispatch" => {
                self.account_page =
                    p["uri"] == "/api/admin/accounts?page=1&pageSize=100&provider=openai";
                if !self.account_page {
                    assert_eq!(
                        p["uri"],
                        "/api/admin/account-groups/options?page=1&pageSize=100"
                    );
                }
                assert_eq!(p["method"], "GET");
                assert_eq!(p["headers"], json!([]));
                if self.groups_unavailable && !self.account_page {
                    return Err(PluginFault::new(ErrorCode::Fault, "目录暂时不可用"));
                }
                self.read_group = false;
                empty(
                    json!({"status":200,"version":"HTTP/1.1","headers":[],"body":{"kind":"handle","handle":"group-body"},"response":null,"session":false}),
                )
            }
            "host.http.body_read" => {
                if self.read_group {
                    empty(json!({"eof":true,"trailers":null}))
                } else {
                    self.read_group = true;
                    if self.account_page {
                        let items=self.ids.iter().map(|id|json!({
                            "id":id,"enabled":!self.disabled,"status":self.status.unwrap_or("normal"),"scheduleDuty":self.duty,
                            "capacity":{"usedSlots":2,"totalSlots":5},
                            "quota":{"windows":[{"key":"codex:18000s","accountWide":true,"usedPercent":85,"resetAt":"2027-01-01T00:00:00Z"}]},
                            "quotaSettings":{"codex:18000s":{"limitPercent":80,"warmup":{"model":"private"}}}
                        })).collect::<Vec<_>>();
                        return Ok((json!({"eof":false,"trailers":null}),serde_json::to_vec(&json!({"code":200,"data":{"items":items,"page":{"page":1,"totalPages":1}}})).unwrap()));
                    }
                    Ok((
                        json!({"eof":false,"trailers":null}),
                        serde_json::to_vec(
                            &json!({"code":200,"data":{"items":[{"id":"g","name":"测试组"}]}}),
                        )
                        .unwrap(),
                    ))
                }
            }
            "host.keys.list" => {
                empty(json!({"keys":[{"id":"k","name":"测试","enabled":true}],"next_cursor":null}))
            }
            "host.auth.list" => {
                assert_eq!(p, &json!({}));
                assert_eq!(
                    query,
                    json!({"provider_id":"openai","cursor":null,"limit":200})
                );
                payload(
                    json!({"accounts":self.ids.iter().map(|id|json!({"account_id":id,"provider_id":"openai","credential_revision":1,"name":id,"authentication_kind":"oauth","enabled":!self.disabled,"credential_state":"ready","has_refresh_token":true})).collect::<Vec<_>>(),"next_cursor":null}),
                )
            }
            "host.data.accounts.list" => payload(
                json!({"schema_version":1,"accounts":self.ids.iter().map(|id|json!({"account_id":id,"provider_id":"openai","name":id,"group_ids":["g"],"enabled":!self.disabled,"updated_at_ms":0})).collect::<Vec<_>>(),"next_cursor":null}),
            ),
            "host.data.keys.get" => payload(
                json!({"schema_version":1,"client_key_id":"k","enabled":true,"group_ids":["g"]}),
            ),
            "host.models.list" => {
                assert_eq!(p["client_key_id"], "k");
                assert_eq!(p["protocol"], "codex");
                let models = if self.hidden {
                    json!([])
                } else {
                    json!(["test", "test", "team"])
                };
                empty(json!({"models":models}))
            }
            "host.services.call" => {
                assert_eq!(p["operation"], "settings.load");
                empty(json!({"Ok":{"model_mappings":{"team":"test"}}}))
            }
            "host.data.access.check" => {
                if self.alias && !query["upstream_model"].is_null() {
                    assert_eq!(query["upstream_model"], "test");
                }
                payload(
                    json!({"schema_version":1,"client_key_id":"k","accounts":query["account_ids"].as_array().unwrap().iter().map(|id|json!({"account_id":id,"allowed":!self.deny || query["upstream_model"].is_null()})).collect::<Vec<_>>()}),
                )
            }
            "host.model.execute_stream" => {
                assert_eq!(p["client_key_id"], "k");
                assert!(self.ids.iter().any(|id| p["account_id"] == *id));
                assert!(p["previous_response_id"].is_null());
                assert_eq!(query["store"], false);
                self.requests.push(query);
                empty(json!({"request_id":"r","stream":"s"}))
            }
            "host.model.stream_read" => {
                let batch = ModelEventBatch {
                    events: vec![
                        ExecutionEvent::canonical(CanonicalEvent::TextDelta {
                            index: 0,
                            text: "42".into(),
                        }),
                        ExecutionEvent::canonical(CanonicalEvent::Completed {
                            id: "r".into(),
                            model: Some("test".into()),
                            reason: FinishReason::Stop,
                        }),
                    ],
                };
                Ok((json!({"events":2,"end":true}), batch.encode().unwrap()))
            }
            "host.model.stream_close" => {
                self.closes += 1;
                empty(json!({}))
            }
            _ => panic!("未知回调 {m}"),
        }
    }
    async fn api(&mut self, peer: &mut Peer, path: &str, data: Option<Value>) -> (u64, Value) {
        peer.api(
            if data.is_some() { "POST" } else { "GET" },
            path,
            data,
            |m, p, b| self.serve(m, p, b),
        )
        .await
    }
    async fn tick(&mut self, peer: &mut Peer) {
        result(
            &peer
                .call_with(
                    "plugin.reconcile",
                    Stage::Maintenance,
                    json!({}),
                    vec![],
                    |m, p, b| self.serve(m, p, b),
                )
                .await,
        );
    }
    async fn setup(&mut self, peer: &mut Peer, auto: bool) -> Value {
        let (code, o) = self.api(peer, "overview", None).await;
        assert_eq!(code, 200, "{o}");
        let mut config = o["config"].clone();
        // 0.2.0 的存量配置不含 inspectionMode，保持原有的滚动间隔。
        config.as_object_mut().unwrap().remove("inspectionMode");
        config["interval"] = json!(1);
        config["rotation"] = json!(true);
        config["automatic"] = json!(auto);
        config["model"] = json!("test");
        config["key"] = json!("k");
        let draft = json!({"revision":null,"config":config,"ids":self.ids});
        let (code, preview) = self.api(peer, "preview", Some(draft.clone())).await;
        assert_eq!(code, 200, "{preview}");
        assert_eq!(preview["ids"], json!(self.ids));
        assert!(self.state.is_empty());
        let (code, response) = self.api(peer, "save", Some(draft.clone())).await;
        assert_eq!(code, 200, "{response}");
        assert_eq!(response["revision"], 1);
        draft
    }
}
#[tokio::test]
async fn preview_cas_and_dynamic_roster() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into(), "b".into(), "c".into()],
        ..Fake::default()
    };
    let draft = h.setup(&mut p, false).await;
    assert_eq!(h.api(&mut p, "save", Some(draft)).await.0, 409);
    let candidates:Vec<_>=h.ids.iter().map(|id|json!({"account_id":id,"role":"ordinary","session_bound":false,"available":true,"weight":1,"in_flight":0,"maximum_concurrency":2})).collect();
    let r = p
        .call_with(
            "policy.schedule_account",
            Stage::Scheduling,
            json!({"provider":"openai","request_id":"r","attempt_index":0,"candidates":candidates}),
            vec![],
            |m, v, b| h.serve(m, v, b),
        )
        .await;
    assert_eq!(
        result(&r)["exclude_account_ids"].as_array().unwrap().len(),
        1
    );
    h.ids.push("d".into());
    h.tick(&mut p).await;
    assert!(h.state["plan"].1["rows"].get("d").is_some());
    assert!(h.requests.is_empty());
}
#[tokio::test]
async fn shared_cooldown_survives_restart_and_wrong_answer_does_not_reschedule() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    h.setup(&mut p, true).await;
    let before = h.state["plan"].clone();
    h.tick(&mut p).await;
    assert_eq!(h.requests.len(), 1);
    assert_eq!(h.closes, 1);
    drop(p);
    let mut p = Peer::start().await;
    h.tick(&mut p).await;
    let manual = json!({"revision":1,"id":"a","method":"fingerprint"});
    assert_eq!(h.api(&mut p, "inspect", Some(manual)).await.0, 409);
    let (_, v) = h.api(&mut p, "history", Some(json!(["a"]))).await;
    assert_eq!(v["entries"]["a"][0]["status"], "miss");
    assert_eq!(h.state["plan"], before);
    assert_eq!(h.requests.len(), 1);
}
#[tokio::test]
async fn no_dispatch_after_denial_or_lost_claim() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    h.setup(&mut p, true).await;
    h.deny = true;
    h.tick(&mut p).await;
    h.deny = false;
    h.conflict = true;
    h.tick(&mut p).await;
    assert!(h.requests.is_empty());
}
#[tokio::test]
async fn fingerprint_is_three_distinct_sessions_no_retry() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    h.setup(&mut p, false).await;
    let manual = json!({"revision":1,"id":"a","method":"fingerprint"});
    let (code, e) = h.api(&mut p, "inspect", Some(manual)).await;
    assert_eq!(code, 200, "{e}");
    assert_eq!(e["status"], "unknown");
    assert_eq!(h.closes, 3);
    assert_eq!(h.requests.len(), 3);
    assert_ne!(
        h.requests[0]["prompt_cache_key"],
        h.requests[1]["prompt_cache_key"]
    );
}

#[tokio::test]
async fn binary_registers_and_stops_over_stdio() {
    use gateway_plugin_sdk::{
        CallContext, Frame, Message, PROTOCOL_VERSION,
        call::registration::Registration,
        client::{read_frame, write_frame},
    };
    use std::{process::Stdio, time::Duration};
    let binary = std::env::var_os("CPR_TEST_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_cpr-codex-manager").into());
    let mut child = tokio::process::Command::new(binary)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        write_frame(&mut input, &support::hello(PROTOCOL_VERSION, json!({})))
            .await
            .unwrap();
        let ready = read_frame(&mut output).await.unwrap();
        assert!(matches!(
            ready.message,
            Message::Ready {
                protocol_version: PROTOCOL_VERSION,
                ..
            }
        ));
        let call = Frame::control(Message::Call {
            id: 1,
            method: "plugin.register".into(),
            context: CallContext {
                request: None,
                call_id: 1,
                instance_id: "test-instance".into(),
                generation: 1,
                incarnation: "test-session".into(),
                stage: Stage::Registration,
                timeout_ms: 5000,
                resource_stream: false,
                resource_scope_id: "test-scope".into(),
                request_id: None,
                attempt_id: None,
                account_id: None,
                credential_revision: None,
            },
            params: json!({}),
        });
        write_frame(&mut input, &call).await.unwrap();
        let frame = read_frame(&mut output).await.unwrap();
        let reg: Registration = serde_json::from_value(result(&frame).clone()).unwrap();
        assert_eq!(
            reg.contributes,
            cpr_codex_manager::manifest().unwrap().contributes
        );
        write_frame(&mut input, &Frame::control(Message::Shutdown))
            .await
            .unwrap();
        assert!(child.wait().await.unwrap().success());
    })
    .await
    .expect("插件握手或关闭超时");
}

#[tokio::test]
async fn group_labels_are_optional_and_never_change_membership() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    let (code, before) = h.api(&mut p, "overview", None).await;
    assert_eq!(code, 200);
    assert_eq!(before["groups"]["g"], "测试组");
    h.groups_unavailable = true;
    let (code, after) = h.api(&mut p, "overview", None).await;
    assert_eq!(code, 200);
    assert_eq!(after["groups"], json!({}));
    assert_eq!(before["accounts"], after["accounts"]);
}

#[tokio::test]
async fn host_restrictions_prevent_inspection_without_claiming_cooldown() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    h.setup(&mut p, true).await;
    let manual = json!({"revision":1,"id":"a","method":"candy"});
    for (status, duty) in [
        ("normal", Some("offDuty")),
        ("normal", Some("quotaReached")),
        ("quota_paused", None),
        ("quota_exhausted", None),
        ("error", None),
        ("rate_limited", None),
    ] {
        h.status = Some(status);
        h.duty = duty;
        h.tick(&mut p).await;
        assert_eq!(h.api(&mut p, "inspect", Some(manual.clone())).await.0, 409);
        assert!(h.state["plan"].1["rows"].get("a").is_some());
        assert!(h.requests.is_empty());
        assert!(!h.state.keys().any(|k| k.starts_with("a-")));
    }
    h.status = None;
    h.duty = Some("onDuty");
    h.disabled = true;
    assert_eq!(h.api(&mut p, "inspect", Some(manual)).await.0, 409);
    h.tick(&mut p).await;
    assert!(h.state["plan"].1["rows"].get("a").is_none());
    assert!(h.requests.is_empty());
    h.disabled = false;
    h.tick(&mut p).await;
    assert_eq!(h.requests.len(), 1);
}

fn ledger_key(id: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("a-{:x}", Sha256::digest(id.as_bytes()))
}

fn sample(at: i64) -> Value {
    json!({"at":at,"method":"candy","manual":false,"model":"test","effort":null,
        "version":"v1","status":"pass","note":"符合预期值 21","elapsed":1234,
        "usage":{"input_tokens":7,"output_tokens":5,"reasoning_tokens":null},"requests":1})
}
#[tokio::test]
async fn migration_and_range_queries_preserve_live_history_and_remove_orphans() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into(), "b".into()],
        ..Fake::default()
    };
    h.setup(&mut p, false).await;
    let now = chrono::Utc::now().timestamp_millis();
    const H: i64 = 3600000;
    let entries = [721, 719, 337, 169, 49, 25, 23, 1].map(|hours| sample(now - hours * H));
    let ledger = json!({"index":8,"entries":entries});
    let records = json!([
        {"key":ledger_key("a"),"value":ledger,"version":1},
        {"key":ledger_key("removed"),"value":ledger,"version":2},
        {"key":"plan","value":h.state["plan"].1,"version":3},
        {"key":ledger_key("b"),"value":{"index":1,"entries":[sample(now-721*H)]},"version":4},
        {"key":"sync","value":{"at":0,"cursor":0},"version":5}
    ]);
    let body = json!({"namespace":"manager","from_schema_version":1,"to_schema_version":2,"records":records});
    let resp = p
        .call_with(
            "plugin.state.migrate",
            Stage::Configuration,
            json!({}),
            serde_json::to_vec(&body).unwrap(),
            |m, p, b| h.serve(m, p, b),
        )
        .await;
    result(&resp);
    let migration: Value = serde_json::from_slice(&resp.payload).unwrap();
    let changes = &migration["changes"];
    assert_eq!(changes[1]["action"], "delete");
    assert_eq!(changes[2]["action"], "keep");
    assert_eq!(changes[3]["action"], "delete");
    assert_eq!(changes[4]["value"]["known"].as_array().unwrap().len(), 2);
    assert_eq!(changes[0]["value"]["first"], now - 719 * H);
    h.state
        .insert(ledger_key("a"), (3, changes[0]["value"].clone()));
    for (days, n) in [(1, 2), (2, 3), (7, 4), (14, 5), (30, 7)] {
        let (code, v) = h
            .api(
                &mut p,
                "history",
                Some(json!({"days":days,"ids":["a","removed"]})),
            )
            .await;
        assert_eq!(code, 200);
        assert_eq!(v["entries"]["a"].as_array().unwrap().len(), n);
        assert!(v["entries"].get("removed").is_none());
        assert_eq!(v["requests"], n);
        assert_eq!(v["tokens"], n * 12);
    }
    let (code, v) = h
        .api(
            &mut p,
            "history",
            Some(json!({"id":"a","start":now-25*H,"end":now-H})),
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(v.as_array().unwrap().len(), 2);
    assert_eq!(v[0]["at"], now - 23 * H);
    for bad in [
        json!({"days":31,"ids":["a"]}),
        json!({"id":"a","start":0,"end":now}),
        json!({"id":"removed","start":0,"end":H}),
    ] {
        assert_eq!(h.api(&mut p, "history", Some(bad)).await.0, 400);
    }
}

#[tokio::test]
async fn archived_gaps_keep_their_real_windows_and_expire_without_inspections() {
    const H: i64 = 3600000;
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    h.setup(&mut p, false).await;
    h.tick(&mut p).await;
    let k = ledger_key("a");
    let g = format!("g-{k}");
    let now = chrono::Utc::now().timestamp_millis();
    let spans = json!([
        [now - 8 * H, now - 5 * H, "rest"],
        [now - 5 * H, now - H, "quota"]
    ]);
    for span in spans.as_array().unwrap() {
        h.state.get_mut("sync").unwrap().1["observations"]["pending"][&k] = json!([1, span]);
        h.tick(&mut p).await;
    }
    let q = json!({"ids":["a"],"days":1});
    let (_, data) = h.api(&mut p, "history", Some(q.clone())).await;
    assert_eq!(data["gaps"]["a"], spans);
    assert_eq!(data["requests"], 0);
    assert!(!h.state.contains_key(&k));
    for filter in [
        json!({"ids":["a"],"days":1,"method":"candy"}),
        json!({"ids":["a"],"days":1,"windows":true}),
    ] {
        assert_eq!(
            h.api(&mut p, "history", Some(filter)).await.1["gaps"],
            json!({})
        );
    }
    let saved = h.state[&g].clone();
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    let expired = BASE64_STANDARD.encode(miniz_oxide::deflate::compress_to_vec_zlib(
        br#"[[1000,2000,"quota"]]"#,
        6,
    ));
    h.state.get_mut(&g).unwrap().1 = json!({"data":expired});
    h.state.get_mut("sync").unwrap().1["observations"]["oldest"][&k] = json!(2000);
    assert_eq!(h.api(&mut p, "history", Some(q)).await.1["gaps"], json!({}));
    h.tick(&mut p).await;
    assert!(!h.state.contains_key(&g));
    h.state.insert(g.clone(), saved);
    h.ids.clear();
    h.tick(&mut p).await;
    assert!(!h.state.contains_key(&g));
    assert!(h.requests.is_empty());
}

#[tokio::test]
async fn overview_exposes_only_safe_quota_and_capacity_fields() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        status: Some("quota_paused"),
        ..Fake::default()
    };
    let (_, data) = h.api(&mut p, "overview", None).await;
    let a = &data["availability"]["a"];
    assert_eq!(a["blocked"], "额度暂停");
    assert_eq!(a["capacity"]["usedSlots"], 2);
    assert_eq!(
        a["short"],
        json!({"used":85.0,"limit":80,"stale":false,"resetAt":"2027-01-01T00:00:00Z"})
    );
    assert!(a["week"].is_null());
    assert!(h.requests.is_empty());
}

#[tokio::test]
async fn cleanup_works_with_features_off_and_distinguishes_disabled_from_deleted() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    let mut d = h.setup(&mut p, false).await;
    d["revision"] = json!(1);
    d["config"]["rotation"] = json!(false);
    d["config"]["scope"] = json!({"type":"fixed","ids":["a"]});
    assert_eq!(h.api(&mut p, "save", Some(d)).await.0, 200);
    assert_eq!(
        h.api(
            &mut p,
            "inspect",
            Some(json!({"revision":2,"id":"a","method":"candy"}))
        )
        .await
        .0,
        200
    );
    let k = ledger_key("a");
    let current = h.state[&k].clone();
    h.disabled = true;
    h.tick(&mut p).await;
    assert_eq!(h.state[&k], current);
    assert_eq!(h.state["plan"].1["config"]["scope"]["ids"], json!(["a"]));
    // 将冷账号账本时钟移到 30 天前，不再写入也应当被回收。
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    let old = json!({"index":1,"entries":[sample(1000)]});
    let data = BASE64_STANDARD.encode(miniz_oxide::deflate::compress_to_vec_zlib(
        &serde_json::to_vec(&old).unwrap(),
        6,
    ));
    h.state.insert(
        k.clone(),
        (
            7,
            json!({"first":1000,"last":1000,"running":false,"data":data}),
        ),
    );
    h.tick(&mut p).await;
    assert!(!h.state.contains_key(&k));
    h.state.insert(k.clone(), current);
    h.ids.clear();
    h.tick(&mut p).await;
    assert!(!h.state.contains_key(&k));
    assert_eq!(h.state["plan"].1["config"]["scope"]["ids"], json!([]));
    assert_eq!(h.requests.len(), 1);
}

#[tokio::test]
async fn key_catalog_and_alias_preflight_are_separate_from_the_requested_model() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        alias: true,
        ..Fake::default()
    };
    let mut draft = h.setup(&mut p, false).await;
    let (code, models) = h.api(&mut p, "models", Some(json!({"key":"k"}))).await;
    assert_eq!(code, 200);
    assert_eq!(models, json!(["team", "test"]));
    draft["config"]["model"] = json!("team");
    draft["revision"] = json!(1);
    h.deny = true;
    let (_, v) = h.api(&mut p, "preview", Some(draft.clone())).await;
    assert_eq!(v["access"]["restricted"], json!(["a"]));
    h.deny = false;
    assert_eq!(h.api(&mut p, "save", Some(draft)).await.0, 200);
    let job = json!({"id":"a","method":"ding","revision":2});
    h.hidden = true;
    assert_eq!(h.api(&mut p, "inspect", Some(job.clone())).await.0, 403);
    assert!(h.requests.is_empty());
    h.hidden = false;
    assert_eq!(h.api(&mut p, "inspect", Some(job)).await.0, 200);
    assert_eq!(h.requests[0]["model"], "team");
}

#[tokio::test]
async fn budget_refuses_partial_fingerprints_and_survives_restart_and_races() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    let mut d = h.setup(&mut p, false).await;
    d["revision"] = json!(1);
    d["config"]["dailyLimit"] = json!(2);
    assert_eq!(h.api(&mut p, "save", Some(d.clone())).await.0, 200);
    let job = json!({"revision":2,"method":"fingerprint","id":"a"});
    assert_eq!(h.api(&mut p, "inspect", Some(job)).await.0, 429);
    assert!(h.requests.is_empty());
    assert!(!h.state.contains_key(&ledger_key("a")));
    let job = json!({"revision":2,"method":"trace","id":"a"});
    h.conflict = true;
    assert_eq!(h.api(&mut p, "inspect", Some(job.clone())).await.0, 409);
    assert_eq!(h.state["inspection-budget"].1["used"], 0);
    h.conflict = false;
    assert_eq!(h.api(&mut p, "inspect", Some(job)).await.0, 200);
    drop(p);
    let mut p = Peer::start().await;
    assert_eq!(h.api(&mut p, "overview", None).await.1["budget"]["used"], 1);
    d["revision"] = json!(2);
    d["config"]["dailyLimit"] = json!(1);
    d["config"]["automatic"] = json!(true);
    assert_eq!(h.api(&mut p, "save", Some(d)).await.0, 200);
    h.state.remove(&ledger_key("a"));
    h.tick(&mut p).await;
    assert_eq!(h.requests.len(), 1);
    assert!(!h.state.contains_key(&ledger_key("a")));
}

#[tokio::test]
async fn comparable_history_preserves_unfiltered_cooldown_and_excludes_different_settings() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    let mut draft = h.setup(&mut p, false).await;
    let (_, e) = h
        .api(
            &mut p,
            "inspect",
            Some(json!({"method":"sudoku","id":"a","revision":1})),
        )
        .await;
    assert_eq!(e["version"], "v2");
    assert_eq!(e["mappedModel"], "test");
    assert_eq!(e["keyId"], "k");
    let q = json!({"ids":["a"],"days":1,"same":true,"method":"sudoku"});
    let (_, r) = h.api(&mut p, "history", Some(q.clone())).await;
    assert_eq!(r["entries"]["a"][0]["method"], "sudoku");
    let (_, windows) = h
        .api(
            &mut p,
            "history",
            Some(json!({"ids":["a"],"days":1,"windows":true})),
        )
        .await;
    assert_eq!(windows["entries"]["a"], json!([]));
    assert_eq!(windows["last"]["a"], e["at"]);
    assert_eq!(windows["requests"], 0);
    draft["revision"] = json!(1);
    draft["config"]["effort"] = json!("high");
    assert_eq!(h.api(&mut p, "save", Some(draft)).await.0, 200);
    let (_, r) = h.api(&mut p, "history", Some(q)).await;
    assert_eq!(r["entries"]["a"], json!([]));
    assert_eq!(r["last"]["a"], e["at"]);
    assert_eq!(r["requests"], 0);
}

async fn preview_and_start(h: &mut Fake, p: &mut Peer, mode: &str, rev: u64) -> Value {
    let mut job = json!({"revision":rev,"mode":mode,"method":"paths","ids":h.ids});
    let (code, preview) = h.api(p, "compare-preview", Some(job.clone())).await;
    assert_eq!(code, 200, "{preview}");
    job["target"] = preview["batch"]["target"].clone();
    job["serial"] = preview["serial"].clone();
    let (code, v) = h.api(p, "compare-start", Some(job.clone())).await;
    assert_eq!(code, 200, "{v}");
    assert_eq!(h.api(p, "compare-start", Some(job)).await.0, 409);
    v["batch"].clone()
}
#[tokio::test]
async fn next_question_takes_one_normal_slot_and_is_not_replayed() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    h.setup(&mut p, true).await;
    let b = preview_and_start(&mut h, &mut p, "next", 1).await;
    assert_eq!(b["rows"]["a"]["status"], "waiting");
    assert!(h.requests.is_empty());
    drop(p);
    let mut p = Peer::start().await;
    h.tick(&mut p).await;
    h.tick(&mut p).await;
    assert_eq!(h.requests.len(), 1);
    assert!(
        h.requests[0]["input"][1]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("坐标")
    );
    let final_batch = h.api(&mut p, "comparison", None).await.1;
    assert_eq!(final_batch["batch"]["rows"]["a"]["status"], "miss");
    assert_eq!(h.state["inspection-budget"].1["used"], 1);
    let (_, hist) = h.api(&mut p, "history", Some(json!(["a"]))).await;
    assert_eq!(hist["entries"]["a"][0]["manual"], false);
    h.ids.clear();
    h.tick(&mut p).await;
    assert!(h.api(&mut p, "comparison", None).await.1["batch"].is_null());
}
#[tokio::test]
async fn comparison_honors_stop_budget_and_host_restrictions() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into(), "b".into()],
        ..Fake::default()
    };
    let mut draft = h.setup(&mut p, false).await;
    draft["revision"] = json!(1);
    draft["config"]["rotation"] = json!(false);
    draft["config"]["dailyLimit"] = json!(1);
    assert_eq!(h.api(&mut p, "save", Some(draft)).await.0, 200);
    let b = preview_and_start(&mut h, &mut p, "now", 2).await;
    assert_eq!(b["rows"]["b"]["note"], "今日预算不足");
    assert_eq!(
        h.api(&mut p, "compare-stop", Some(json!({"id":b["id"]})))
            .await
            .0,
        200
    );
    h.tick(&mut p).await;
    assert!(h.requests.is_empty());
    preview_and_start(&mut h, &mut p, "now", 2).await;
    h.duty = Some("offDuty");
    h.tick(&mut p).await;
    assert!(h.requests.is_empty());
    h.duty = None;
    preview_and_start(&mut h, &mut p, "now", 2).await;
    h.tick(&mut p).await;
    assert_eq!(h.requests.len(), 1);
    assert_eq!(h.state["inspection-budget"].1["used"], 1);
}
#[tokio::test]
async fn two_accounts_same_question_independent_sessions_and_results() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into(), "b".into()],
        ..Fake::default()
    };
    let mut draft = h.setup(&mut p, false).await;
    draft["revision"] = json!(1);
    draft["config"]["rotation"] = json!(false);
    assert_eq!(h.api(&mut p, "save", Some(draft)).await.0, 200);
    preview_and_start(&mut h, &mut p, "now", 2).await;
    h.tick(&mut p).await;
    assert_eq!(h.requests.len(), 2);
    assert_eq!(
        h.requests[0]["input"][1]["content"],
        h.requests[1]["input"][1]["content"]
    );
    assert_ne!(
        h.requests[0]["prompt_cache_key"],
        h.requests[1]["prompt_cache_key"]
    );
    let b = h.api(&mut p, "comparison", None).await.1;
    for id in ["a", "b"] {
        assert_eq!(b["batch"]["rows"][id]["status"], "miss");
    }
    assert_eq!(h.state["inspection-budget"].1["used"], 2);
}

#[tokio::test]
async fn comparison_does_not_mutate_on_preview_or_survive_configuration_changes() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    let mut d = h.setup(&mut p, false).await;
    let mut job = json!({"ids":["a"],"method":"fingerprint","revision":1,"mode":"now"});
    assert_eq!(
        h.api(&mut p, "compare-preview", Some(job.clone())).await.0,
        400
    );
    job["method"] = json!("trace");
    job["mode"] = json!("next");
    assert_eq!(
        h.api(&mut p, "compare-preview", Some(job.clone())).await.0,
        400
    );
    job["mode"] = json!("now");
    let before = h.state.clone();
    assert_eq!(h.api(&mut p, "compare-preview", Some(job)).await.0, 200);
    assert_eq!(before, h.state);
    preview_and_start(&mut h, &mut p, "now", 1).await;
    d["revision"] = json!(1);
    assert_eq!(
        h.api(&mut p, "save", Some(d.clone())).await.1["revision"],
        1
    );
    d["config"]["effort"] = json!("low");
    assert_eq!(h.api(&mut p, "save", Some(d)).await.1["revision"], 2);
    h.tick(&mut p).await;
    let report = h.api(&mut p, "comparison", None).await.1;
    assert_eq!(report["batch"]["rows"]["a"]["status"], "skipped");
    assert!(h.requests.is_empty());
    assert!(!h.state.contains_key("inspection-budget"));
}

#[tokio::test]
async fn new_settings_reject_missing_models_and_invalid_budgets() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: vec!["a".into()],
        ..Fake::default()
    };
    let mut d = h.setup(&mut p, false).await;
    d["revision"] = json!(1);
    d["config"]["model"] = json!("unlisted");
    assert_eq!(h.api(&mut p, "save", Some(d.clone())).await.0, 403);
    d["config"]["model"] = json!("test");
    for cap in [0, 36001] {
        d["config"]["dailyLimit"] = json!(cap);
        assert_eq!(h.api(&mut p, "save", Some(d.clone())).await.0, 400);
    }
    assert_eq!(h.state["plan"].0, 1);
    assert!(h.requests.is_empty());
}

#[tokio::test]
async fn window_activation_checks_host_then_claims_the_normal_slot_once() {
    const H: i64 = 3600000;
    for (mode, replace) in [("global", false), ("individual", true)] {
        let mut p = Peer::start().await;
        let mut h = Fake {
            ids: vec!["a".into(), "b".into(), "c".into()],
            ..Fake::default()
        };
        let (_, o) = h.api(&mut p, "overview", None).await;
        assert_eq!(o["config"]["inspectionMode"], "global");
        assert_eq!(o["config"]["interval"], 4);
        assert_eq!(o["config"]["automatic"], false);
        let mut d = h.setup(&mut p, false).await;
        assert_eq!(
            h.api(&mut p, "overview", None).await.1["config"]["inspectionMode"],
            "interval"
        );
        d["revision"] = json!(1);
        d["config"]["inspectionMode"] = json!(mode);
        d["config"]["automatic"] = json!(true);
        d["config"]["hours"] = json!(16);
        let now = chrono::Utc::now().timestamp_millis();
        // 选一个不靠近边界的窗口，构造即将交班的短值班段，无须修改系统时钟。
        let hours = (1..=16)
            .find(|&v| (60_000..v * H - 60_000).contains(&((now + 8 * H) % (v * H))))
            .unwrap();
        d["config"]["interval"] = json!(hours);
        assert_eq!(h.api(&mut p, "save", Some(d)).await.0, 200);
        let rows = &mut h.state.get_mut("plan").unwrap().1["rows"];
        rows["a"] = json!({"first":now+30_000,"since":now-10_000,"carry":null});
        for id in ["b", "c"] {
            rows[id] = json!({"first":now+20*H,"since":now+20*H,"carry":null});
        }
        if replace {
            preview_and_start(&mut h, &mut p, "next", 2).await;
        }
        h.duty = Some("offDuty");
        h.tick(&mut p).await;
        assert!(h.requests.is_empty());
        assert!(!h.state.contains_key("inspection-budget"));
        let query = json!({"ids":["a"],"days":1});
        let (_, blocked) = h.api(&mut p, "history", Some(query.clone())).await;
        assert_eq!(blocked["gaps"]["a"][0][2], "host");
        assert_eq!(blocked["requests"], 0);
        assert!(blocked["last"].get("a").is_none());
        h.duty = None;
        h.tick(&mut p).await;
        assert_eq!(h.requests.len(), 1);
        let (_, measured) = h.api(&mut p, "history", Some(query)).await;
        assert!(measured["gaps"].get("a").is_none());
        assert_eq!(measured["entries"]["a"][0]["window"][1], hours);
        assert!(measured["latest"]["a"][0].is_number());
        let (_, r) = h.api(&mut p, "history", Some(json!(["a"]))).await;
        let e = &r["entries"]["a"][0];
        let serial = (now + 8 * H) / (hours * H);
        assert_eq!(
            e["method"],
            if replace {
                "paths"
            } else if serial % 2 == 0 {
                "candy"
            } else {
                "ding"
            }
        );
        assert_eq!(e["window"], json!([serial * hours * H - 8 * H, hours]));
        assert_eq!(e["replacement"].as_bool().unwrap_or(false), replace);
        assert_eq!(e["manual"], false);
        let (code, groups) = h
            .api(
                &mut p,
                "history",
                Some(json!({"ids":["a"],"days":1,"windows":true,"same":true})),
            )
            .await;
        assert_eq!(code, 200);
        assert_eq!(
            groups["entries"]["a"][0]["window"],
            json!([serial * hours * H - 8 * H, hours, 0, replace])
        );
        assert_eq!(groups["requests"], 1);
        drop(p);
        let mut p = Peer::start().await;
        h.tick(&mut p).await;
        assert_eq!(h.state["inspection-budget"].1["used"], 1);
        assert_eq!(h.requests.len(), 1);
    }
}

#[tokio::test]
async fn forecast_is_paged_stable_and_never_sends_or_claims_a_probe() {
    let mut p = Peer::start().await;
    let mut h = Fake {
        ids: (0..12).map(|i| format!("test-{i:02}")).collect(),
        ..Fake::default()
    };
    let mut d = h.setup(&mut p, false).await;
    d["revision"] = json!(1);
    d["config"]["inspectionMode"] = json!("global");
    d["config"]["interval"] = json!(4);
    d["config"]["rotation"] = json!(false);
    d["config"]["automatic"] = json!(true);
    assert_eq!(h.api(&mut p, "save", Some(d.clone())).await.0, 200);
    d["revision"] = json!(2);
    d["forecastPage"] = json!(0);
    let before = h.state.clone();
    let (code, response) = h.api(&mut p, "preview", Some(d.clone())).await;
    assert_eq!(code, 200, "{response}");
    let plan = &response["forecast"];
    assert_eq!(plan["total"], 12);
    assert_eq!(plan["estimate"], 72);
    assert_eq!(plan["rows"].as_array().unwrap().len(), 10);
    let cols = plan["columns"].as_array().unwrap();
    assert_eq!(cols.len(), 6);
    for row in plan["rows"].as_array().unwrap() {
        for (i, c) in row["cells"].as_array().unwrap().iter().enumerate() {
            let at = c["at"].as_i64().unwrap();
            assert!(
                (cols[i]["start"].as_i64().unwrap()..cols[i]["end"].as_i64().unwrap())
                    .contains(&at)
            );
            assert_eq!(c["method"], cols[i]["method"]);
        }
    }
    drop(p);
    let mut p = Peer::start().await;
    let copy = h.api(&mut p, "preview", Some(d.clone())).await.1;
    // 跨整点时“当前”列可能已经切换。比较相同绝对窗口，排除上一窗已经延期的预测。
    for (a, b) in plan["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(copy["forecast"]["rows"].as_array().unwrap())
    {
        if a["cells"][0]["state"] == "planned"
            && b["cells"][0]["state"] == "planned"
            && cols[0]["start"] == copy["forecast"]["columns"][0]["start"]
        {
            assert_eq!(a, b);
        }
    }
    d["forecastPage"] = json!(1);
    let page = h.api(&mut p, "preview", Some(d.clone())).await.1;
    assert_eq!(page["forecast"]["rows"].as_array().unwrap().len(), 2);
    d["config"]["inspectionMode"] = json!("individual");
    let independent = h.api(&mut p, "preview", Some(d)).await.1;
    assert!(independent["forecast"]["columns"][0]["method"].is_null());
    assert_eq!(
        independent["forecast"]["rows"][0]["cells"][0]["method"],
        "candy"
    );
    assert_eq!(h.state, before);
    assert!(h.requests.is_empty());
}
