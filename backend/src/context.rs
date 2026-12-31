//! 参考插件的新会话完整上下文，协议发送与客户端身份由宿主持有
use crate::model::ReasoningEffort;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub fn request(
    account: &str,
    model: &str,
    effort: Option<ReasoningEffort>,
    instructions: &str,
    prompt: &str,
    full: bool,
) -> Value {
    let thread = Uuid::now_v7();
    let turn = Uuid::now_v7().to_string();
    let now = chrono::Utc::now();
    let namespace = Uuid::new_v5(&Uuid::NAMESPACE_OID, thread.to_string().as_bytes());
    let mut installation: [u8; 16] =
        Sha256::digest(format!("codex-installation:{account}").as_bytes())[..16]
            .try_into()
            .unwrap();
    installation[6] = (installation[6] & 15) | 64;
    installation[8] = (installation[8] & 63) | 128;
    let installation = Uuid::from_bytes(installation).to_string();
    let window = format!("{thread}:0");
    let message = |id: String, role: &str, parts: Vec<(String, String)>| json!({"type":"message","id":id,"role":role,"content":parts.iter().map(|(_,text)|json!({"type":"input_text","text":text})).collect::<Vec<_>>(),"internal_chat_message_metadata_passthrough":{"turn_id":turn,"create_time":now.timestamp_micros() as f64/1e6,"content_item_kinds":parts.iter().map(|(kind,_)|kind).collect::<Vec<_>>()}});
    let mut input = Vec::new();
    if full {
        let context: Value = serde_json::from_slice(include_bytes!("../data/codex_context.json"))
            .expect("固定上下文");
        let tools = serde_json::to_vec(&context["tools"]).unwrap();
        let base = context["base_instructions"].as_str().unwrap();
        input.extend([
        json!({"type":"additional_tools","id":format!("at_{}",Uuid::new_v5(&namespace,&tools)),"role":"developer","tools":context["tools"]}),
        message(
            format!("msg_{}", Uuid::new_v5(&namespace, base.as_bytes())),
            "developer",
            vec![("model.base_instructions".into(), base.into())],
        ),
    ]);
        for (i, m) in context["messages"].as_array().unwrap().iter().enumerate() {
            let mut parts = Vec::new();
            if i == 0 && !instructions.is_empty() {
                parts.push(("generic.developer_instructions".into(), instructions.into()));
            }
            parts.extend(m["content"].as_array().unwrap().iter().map(|p| {
                (
                    p["kind"].as_str().unwrap().into(),
                    p["text"].as_str().unwrap().into(),
                )
            }));
            input.push(message(
                format!("msg_{}", Uuid::now_v7()),
                m["role"].as_str().unwrap(),
                parts,
            ));
        }
        input.push(message(
            format!("msg_{}", Uuid::now_v7()),
            "user",
            vec![(
                "environments.environment_context".into(),
                include_str!("../data/codex_environment.txt")
                    .replace("%s", &now.format("%Y-%m-%d").to_string()),
            )],
        ));
    } else if !instructions.is_empty() {
        input.push(message(
            format!("msg_{}", Uuid::now_v7()),
            "developer",
            vec![("generic.developer_instructions".into(), instructions.into())],
        ));
    }
    input.push(message(
        format!("msg_{}", Uuid::now_v7()),
        "user",
        vec![("user.text".into(), prompt.into())],
    ));
    let metadata = json!({"installation_id":installation,"session_id":thread,"thread_id":thread,"agent_name":"/root","turn_id":turn,"window_id":window,"window_number":0,"context_window_id":Uuid::now_v7(),"request_kind":"turn","history_initialization":"new","root_turn_id":turn,"thread_source":"user","turn_trigger":"user","sandbox":"seccomp","sandbox_mode":"workspace-write","auto_review_enabled":true,"node_repl_auto_review_required":true,"node_repl_disabled":false,"turn_started_at_unix_ms":now.timestamp_millis(),"analytics_enabled":true,"model":model});
    let mut reasoning = json!({"context":"all_turns"});
    if let Some(effort) = effort {
        reasoning["effort"] = json!(effort);
    }
    json!({"model":model,"stream":true,"input":input,"tool_choice":"auto","parallel_tool_calls":false,"reasoning":reasoning,"store":false,"include":["reasoning.encrypted_content"],"prompt_cache_key":thread,"text":{"verbosity":"low"},"client_metadata":{"thread_id":thread,"x-codex-window-id":window,"turn_id":turn,"root_turn_id":turn,"x-codex-turn-metadata":metadata.to_string(),"x-codex-installation-id":installation,"session_id":thread}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn turn_metadata(request: &Value) -> Value {
        serde_json::from_str(
            request["client_metadata"]["x-codex-turn-metadata"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn every_question_has_one_fresh_turn_and_consistent_identifiers() {
        let mut ids = BTreeSet::new();
        let mut installations = BTreeSet::new();
        for full in [true, false, true, false] {
            let body = request(
                "account-a",
                "model-a",
                Some(ReasoningEffort::High),
                "instructions",
                "question",
                full,
            );
            let client = &body["client_metadata"];
            let meta = turn_metadata(&body);
            let thread = client["thread_id"].as_str().unwrap();
            let turn = client["turn_id"].as_str().unwrap();
            for id in [thread, turn, meta["context_window_id"].as_str().unwrap()] {
                assert_eq!(Uuid::parse_str(id).unwrap().get_version_num(), 7);
                assert!(ids.insert(id.to_owned()));
            }
            for name in ["thread_id", "session_id"] {
                assert_eq!(client[name], thread);
                assert_eq!(meta[name], thread);
            }
            for name in ["turn_id", "root_turn_id"] {
                assert_eq!(client[name], turn);
                assert_eq!(meta[name], turn);
            }
            assert_eq!(meta["history_initialization"], "new");
            assert_eq!(meta["model"], body["model"]);
            assert_eq!(meta["window_id"], format!("{thread}:0"));
            assert_eq!(client["x-codex-window-id"], meta["window_id"]);
            assert_eq!(client["x-codex-installation-id"], meta["installation_id"]);
            installations.insert(meta["installation_id"].as_str().unwrap().to_owned());
            assert_eq!(body["prompt_cache_key"], thread);
            assert_eq!(body["reasoning"]["effort"], "high");
            assert_eq!(body["store"], false);
            assert!(body.get("previous_response_id").is_none());
            for item in body["input"].as_array().unwrap() {
                assert!(ids.insert(item["id"].as_str().unwrap().to_owned()));
                if item["type"] == "message" {
                    assert_eq!(
                        item["internal_chat_message_metadata_passthrough"]["turn_id"],
                        turn
                    );
                }
            }
        }
        assert_eq!(installations.len(), 1);
        let other = request("account-b", "model-a", None, "", "question", false);
        assert!(
            !installations.contains(turn_metadata(&other)["installation_id"].as_str().unwrap())
        );
        assert!(other["reasoning"].get("effort").is_none());
    }

    #[test]
    fn full_context_matches_the_pinned_bank_and_light_probe_is_isolated() {
        let context: Value =
            serde_json::from_slice(include_bytes!("../data/codex_context.json")).unwrap();
        let body = request("a", "test", None, "suite instructions", "challenge", true);
        let input = body["input"].as_array().unwrap();
        assert_eq!(input[0]["type"], "additional_tools");
        assert_eq!(input[0]["tools"], context["tools"]);
        assert_eq!(input[1]["content"][0]["text"], context["base_instructions"]);
        assert_eq!(input[2]["content"][0]["text"], "suite instructions");
        let messages = context["messages"].as_array().unwrap();
        assert_eq!(input.len(), messages.len() + 4);
        for (i, m) in messages.iter().enumerate() {
            let item = &input[i + 2];
            assert_eq!(item["role"], m["role"]);
            for (j, part) in m["content"].as_array().unwrap().iter().enumerate() {
                assert_eq!(
                    part["text"],
                    item["content"][j + usize::from(i == 0)]["text"]
                );
            }
        }
        let env = input[input.len() - 2]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(env.contains("<environment_context>") && !env.contains("%s"));
        assert_eq!(input.last().unwrap()["content"][0]["text"], "challenge");
        let light = request("a", "test", None, "独立接梗", "叮咚鸡", false);
        assert_eq!(light["input"].as_array().unwrap().len(), 2);
        assert_eq!(light["input"][0]["role"], "developer");
        assert_eq!(light["input"][0]["content"][0]["text"], "独立接梗");
        assert_eq!(light["input"][1]["role"], "user");
        assert_eq!(
            light["input"][1]["content"],
            json!([{"type":"input_text","text":"叮咚鸡"}])
        );
    }
}
