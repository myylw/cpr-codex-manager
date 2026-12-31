//! 基于 Codex Fingerprint v0.7.0 的受管流式调用。每题只发一次。
use crate::{context, detector, host, policy::Config};
use gateway_plugin_sdk::client::CallCancellation;
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    call::{
        host::{
            ModelEventBatch, ModelExecuteRequest, ModelOperation, ModelStreamCloseRequest,
            ModelStreamReadRequest, ModelStreamReadResult, ModelStreamResult,
        },
        model::{CanonicalEvent, FinishReason},
    },
    client::HostClient,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

fn safe_error(fault: &PluginFault) -> String {
    if let Some(status) = fault.http_status {
        return format!("宿主模型请求失败（HTTP {status}）");
    }
    match fault.code {
        ErrorCode::Cancelled => "检测已取消",
        ErrorCode::Timeout => "模型未在时限内完成回答",
        ErrorCode::PermissionDenied | ErrorCode::Rejected => {
            "账号或模型不在所选 Key 的可用范围内，或当前请求被拒绝"
        }
        ErrorCode::Capacity => "宿主当前并发容量不足",
        _ => "宿主模型请求未完成",
    }
    .into()
}

#[allow(clippy::too_many_arguments)]
async fn execute(
    host: &HostClient,
    account: &str,
    key: &str,
    model: &str,
    body: &[u8],
    stream: &mut Option<String>,

    usage: &mut Usage,
    text: &mut String,
) -> Result<(), PluginFault> {
    let request = ModelExecuteRequest {
        client_key_id: Some(key.into()),
        model: model.into(),
        protocol: "openai".into(),
        operation: ModelOperation::Generate,
        provider: Some("openai".into()),
        account_id: Some(account.into()),
        previous_response_id: None,
    };
    let (started, _): (ModelStreamResult, _) =
        host::metadata(host, "host.model.execute_stream", &request, body.to_vec()).await?;

    *stream = Some(started.stream.clone());
    let mut completed = false;
    loop {
        let (result, payload): (ModelStreamReadResult, _) = host::metadata(
            host,
            "host.model.stream_read",
            &ModelStreamReadRequest {
                stream: started.stream.clone(),
                maximum_bytes: 1024 * 1024,
            },
            Vec::new(),
        )
        .await?;
        if !payload.is_empty() {
            let batch = ModelEventBatch::decode(&payload).map_err(|_| host::invalid())?;
            for event in batch.events {
                for fact in event.facts {
                    match fact {
                        CanonicalEvent::TextDelta { text: delta, .. } => {
                            if text.len() + delta.len() > 64000 {
                                return Err(PluginFault::new(ErrorCode::Upstream, "回答过长"));
                            }
                            text.push_str(&delta);
                        }
                        CanonicalEvent::Usage { usage: u } => {
                            *usage = Usage {
                                input_tokens: u.input_tokens,
                                output_tokens: u.output_tokens,
                                reasoning_tokens: u.reasoning_tokens,
                            };
                        }
                        CanonicalEvent::Completed { reason, .. } => {
                            completed = matches!(reason, FinishReason::Stop);
                        }
                        _ => {}
                    }
                }
            }
        }
        if result.end {
            break;
        }
    }
    if !completed || text.trim().is_empty() {
        return Err(PluginFault::new(ErrorCode::Upstream, "模型未返回完整文本"));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
}

impl Usage {
    pub fn add(&mut self, other: &Self) {
        fn sum(a: &mut Option<u64>, b: Option<u64>) {
            if let Some(b) = b {
                *a = Some(a.unwrap_or_default().saturating_add(b));
            }
        }
        sum(&mut self.input_tokens, other.input_tokens);
        sum(&mut self.output_tokens, other.output_tokens);
        sum(&mut self.reasoning_tokens, other.reasoning_tokens);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    Candy,
    Ding,
    Recurrence,
    Digits,
    Divisors,
    Union,
    Trace,
    Paths,
    Sudoku,
    Fingerprint,
}
impl Method {
    pub const LIGHT: [Self; 9] = [
        Self::Candy,
        Self::Ding,
        Self::Recurrence,
        Self::Digits,
        Self::Divisors,
        Self::Union,
        Self::Trace,
        Self::Paths,
        Self::Sudoku,
    ];
    pub fn version(self) -> &'static str {
        if self == Self::Fingerprint {
            detector::revision()
        } else {
            "v2"
        }
    }
    pub fn instructions(self) -> &'static str {
        match self {
            Self::Ding => {
                "这是一次独立的中文网络暗号接龙。根据用户给出的上半句，直接回复常见的下半句。不要解释，不使用工具。"
            }
            Self::Fingerprint => "",
            _ => {
                "独立完成下面的题目。只使用题面条件，不搜索、不调用工具。自行核对结果，最终只输出一个非负十进制整数，不加单位、标点、代码块或解题过程。"
            }
        }
    }
}
pub fn question(method: Method) -> (&'static str, &'static str) {
    match method{
        Method::Candy=>("在一个黑色的袋子里放有三种口味的糖果，每种糖果有两种不同的形状（圆形和五角星形，不同的形状靠手感可以分辨）。现已知不同口味的糖和不同形状的数量统计如下表。可以按形状分别取糖，但无法辨别口味。参赛者需预先确定两种形状各取多少颗，不能根据口味调整。那么，最少取出多少个糖果才能保证手中同时拥有不同形状的苹果味和桃子味的糖？（同时手中有圆形苹果味匹配五角星桃子味糖果，或者有圆形桃子味匹配五角星苹果味糖果都满足要求）

苹果味 桃子味 西瓜味

圆形 7 9 8

五角星形 7 6 4

只输出最终整数，不要解释。","21"),
        Method::Ding=>("叮咚鸡","大狗叫"),
        Method::Recurrence=>("从 7 开始，每次乘 3 加 5，再取除以 97 的非负余数。重复 6 次得到几？只输出整数。","36"),
        Method::Digits=>("用 0 至 5 六个数字组成无重复数字且能被 5 整除的四位正整数，首位非零。共有多少个？只输出整数。","108"),
        Method::Divisors=>("756 有多少个不同的正因数？只输出整数。","24"),
        Method::Union=>("A、B、C 分别有 60、45、30 个元素。A∩B、A∩C、B∩C 各有 25、18、12 个元素，均包含三者共有的 8 个元素。并集有多少个元素？只输出整数。","88"),
        Method::Trace=>("阅读以下 Python 3 代码，循环中的两个变量同时更新。最后打印的整数是多少？\n\na, b = 2, 5\nfor i in range(1, 6):\n    a, b = b, (a + 2*b + i) % 31\nprint(100*a + b)","1524"),
        Method::Paths=>("从坐标 (0,0) 走到 (5,4)，每步只能让横坐标或纵坐标之一加 1。不能经过 (2,2) 和 (4,3)。共有多少条不同路径？","32"),
        Method::Sudoku=>("补全 4×4 数独，0 表示空格。每行、每列、每个不重叠的 2×2 宫都恰好包含 1、2、3、4。将填好后的第三行从左到右连成一个四位数输出。\n\n1 0 0 4\n0 4 1 0\n2 0 4 0\n0 3 0 1","2143"),
        Method::Fingerprint=>unreachable!("指纹使用独立挑战库"),
    }
}
pub fn grade(m: Method, text: &str) -> (&'static str, String) {
    let expected = question(m).1;
    let text = text.trim();
    if m == Method::Ding {
        if text.contains(expected) {
            ("pass", "命中「大狗叫」".into())
        } else {
            ("miss", "没有命中「大狗叫」".into())
        }
    } else if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        ("unknown", "没有返回单个十进制整数".into())
    } else if text == expected {
        ("pass", format!("符合预期值 {expected}"))
    } else {
        ("miss", format!("与预期值 {expected} 不同"))
    }
}

#[derive(Deserialize)]
pub struct Task {
    system: String,
    user_prefix: String,
    prompt: String,
    expected_count: u64,
}
pub fn tasks(m: Method) -> Vec<Task> {
    if m != Method::Fingerprint {
        return vec![Task {
            system: m.instructions().into(),
            user_prefix: String::new(),
            prompt: question(m).0.into(),
            expected_count: 0,
        }];
    }
    use rand::seq::SliceRandom;
    let mut suite: Vec<Task> =
        serde_json::from_slice(include_bytes!("../data/enrollment-suite.json"))
            .expect("固定挑战库");
    suite.shuffle(&mut rand::rng());
    suite.truncate(3);
    suite
}
pub async fn ask(
    h: &HostClient,
    id: &str,
    c: &Config,
    task: Task,
    usage: &mut Usage,
    cancel: &CallCancellation,
) -> Result<detector::Output, String> {
    let prompt = if task.user_prefix.is_empty() {
        task.prompt
    } else {
        format!("{}\n\nFinal task:\n{}", task.user_prefix, task.prompt)
    };
    let body = serde_json::to_vec(&context::request(
        id,
        &c.model,
        c.effort,
        &task.system,
        &prompt,
        task.expected_count > 0,
    ))
    .map_err(|_| "生成请求失败")?;
    let mut text = String::new();
    let mut stream = None;
    let mut u = Usage::default();
    let result = tokio::select! {
        biased;
        _=cancel.cancelled()=>Err(PluginFault::new(ErrorCode::Cancelled,"取消")),
        r=tokio::time::timeout(Duration::from_secs(if task.expected_count>0{30}else{60}),execute(h,id,&c.key,&c.model,&body,&mut stream,&mut u,&mut text))=>r.unwrap_or_else(|_|Err(PluginFault::new(ErrorCode::Timeout,"超时"))),
    };
    if let Some(stream) = stream {
        let _: Result<(Value, _), _> = host::metadata(
            h,
            "host.model.stream_close",
            &ModelStreamCloseRequest { stream },
            vec![],
        )
        .await;
    }
    usage.add(&u);
    result.map_err(|e| safe_error(&e))?;
    Ok(detector::Output {
        text,
        expected_count: task.expected_count,
    })
}
pub fn fingerprint(model: &str, outputs: &[detector::Output]) -> (&'static str, String) {
    let Ok(a) = detector::analyze(outputs) else {
        return ("unknown", "没有可用的数字序列".into());
    };
    if a.used_outputs != 3
        || !a.sequence.model_like
        || !detector::covers(model)
        || a.probability.is_none_or(|p| p < 0.80)
    {
        return ("unknown", "样本、参考库覆盖或置信度不足".into());
    }
    let status = if detector::equivalent(model, &a.prediction) {
        "pass"
    } else {
        "miss"
    };
    (
        status,
        format!(
            "参考库首位 {} · {:.1}%",
            a.prediction_name,
            a.probability.unwrap_or_default() * 100.
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_thread_per_task() {
        let a = context::request("a", "test", None, "", "叮咚鸡", false);
        let b = context::request("a", "test", None, "", "叮咚鸡", false);
        let meta = &a["client_metadata"];
        assert_eq!(meta["thread_id"], meta["session_id"]);
        assert_eq!(meta["session_id"], a["prompt_cache_key"]);
        assert_ne!(a["prompt_cache_key"], b["prompt_cache_key"]);
        assert_ne!(meta["turn_id"], b["client_metadata"]["turn_id"]);
        assert_eq!(a["store"], false);
        assert!(a.get("previous_response_id").is_none());
        assert_eq!(a["input"].as_array().unwrap().len(), 1);
        assert_eq!(tasks(Method::Fingerprint).len(), 3);
    }
    #[test]
    fn light_tasks_supply_only_their_instructions_and_question() {
        for method in Method::LIGHT {
            let tasks = tasks(method);
            assert_eq!(tasks.len(), 1);
            assert!(!tasks[0].system.is_empty());
            assert_eq!(tasks[0].prompt, question(method).0);
            assert!(!tasks[0].system.contains(question(method).1));
            assert_eq!(tasks[0].expected_count, 0);
            assert_eq!(method.version(), "v2");
        }
    }
    #[test]
    fn grades_only_the_selected_question() {
        for (m, expected) in [
            (Method::Candy, "21"),
            (Method::Recurrence, "36"),
            (Method::Digits, "108"),
            (Method::Divisors, "24"),
            (Method::Union, "88"),
            (Method::Trace, "1524"),
            (Method::Paths, "32"),
            (Method::Sudoku, "2143"),
        ] {
            assert_eq!(grade(m, expected).0, "pass");
            assert_eq!(grade(m, "999").0, "miss");
            assert_eq!(grade(m, "答案是 21").0, "unknown");
        }
        assert_eq!(grade(Method::Ding, "大狗叫！").0, "pass");
        assert_eq!(grade(Method::Ding, "21").0, "miss");
    }
}
