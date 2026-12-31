//! 全实例共用的请求预留数，独立于 CPR 的实际计费。按固定 UTC+8 自然日切换。
use crate::{
    host,
    policy::{DAY, HOUR},
};
use gateway_plugin_sdk::{ErrorCode, PluginFault, client::HostClient};
use serde::{Deserialize, Serialize};

const KEY: &str = "inspection-budget";
const OFFSET: i64 = 8 * HOUR;

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    pub reset_at: i64,
    pub used: usize,
}
impl Budget {
    fn at(mut self, now: i64) -> Self {
        if now >= self.reset_at {
            self.reset_at = ((now + OFFSET).div_euclid(DAY) + 1) * DAY - OFFSET;
            self.used = 0;
        }
        self
    }
    pub fn remaining(&self, limit: Option<usize>) -> usize {
        limit.unwrap_or(usize::MAX).saturating_sub(self.used)
    }
}
pub async fn view(h: &HostClient) -> Result<Budget, PluginFault> {
    Ok(host::get::<Budget>(h, KEY).await?.0.at(host::now()))
}

// 账号认领和全局预算是不同的状态键。先占用完整题目，只有确定未取得账号时退还。
// 已开始、超时或回执不明的请求均不退还。跨日后只在新一天预留尚未发送的部分。
pub async fn reserve(
    h: &HostClient,
    limit: Option<usize>,
    count: usize,
) -> Result<i64, PluginFault> {
    for _ in 0..6 {
        let (old, rev) = host::get::<Budget>(h, KEY).await?;
        let mut current = old.at(host::now());
        if current.remaining(limit) < count {
            return Err(PluginFault::new(ErrorCode::Rejected, "今日巡检预算不足"));
        }
        current.used += count;
        match host::put(h, KEY, &current, rev).await {
            Ok(_) => return Ok(current.reset_at),
            Err(e) if e.code == ErrorCode::Conflict => continue,
            Err(e) => return Err(e),
        }
    }
    Err(PluginFault::new(ErrorCode::Conflict, "巡检预算正在更新"))
}

pub async fn release_unclaimed(h: &HostClient, reset: i64, count: usize) {
    for _ in 0..6 {
        let Ok((mut b, v)) = host::get::<Budget>(h, KEY).await else {
            return;
        };
        if b.reset_at != reset || b.used < count {
            return;
        }
        b.used -= count;
        if !matches!(host::put(h,KEY,&b,v).await, Err(e) if e.code==ErrorCode::Conflict) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn midnight_and_lowering_cap_never_wrap() {
        let b = Budget {
            reset_at: 16 * HOUR,
            used: 7,
        }
        .at(16 * HOUR - 1);
        assert_eq!(b.remaining(Some(3)), 0);
        let next = b.at(16 * HOUR);
        assert_eq!(next.reset_at, 16 * HOUR + DAY);
        assert_eq!(next.remaining(Some(3)), 3);
    }
}
