//! 仅在请求巡检预览时读取当前页的账本。统计全名单的预算参考值不需要逐号读取状态。
use super::{
    comparison, key,
    storage::Packed,
    windows::{Calendar, Timing, Window},
};
use crate::{
    host,
    model::Method,
    policy::{DAY, HOUR, InspectionMode, Plan},
};
use gateway_plugin_sdk::{PluginFault, client::HostClient};
use serde::Serialize;
use std::collections::BTreeSet;
const SIZE: usize = 10;
const COUNT: usize = 6;

pub struct Inputs {
    ids: Vec<String>,
    page: usize,
    accounts: Vec<Account>,
}
struct Account {
    id: String,
    timing: Timing,
    index: usize,
    replacement: Option<(Method, i64)>,
    previous: Option<(Method, bool)>,
}

#[derive(Serialize)]
pub struct Forecast {
    total: usize,
    page: usize,
    estimate: usize,
    columns: Vec<Column>,
    rows: Vec<Row>,
}
#[derive(Serialize)]
struct Column {
    start: i64,
    end: i64,
    method: Option<Method>,
}
#[derive(Serialize)]
struct Row {
    id: String,
    breaks: Vec<[i64; 2]>,
    cells: Vec<Cell>,
}
#[derive(Serialize)]
struct Cell {
    state: &'static str,
    at: Option<i64>,
    method: Option<Method>,
    replacement: bool,
}
impl Cell {
    fn empty(state: &'static str) -> Self {
        Self {
            state,
            at: None,
            method: None,
            replacement: false,
        }
    }
}

pub async fn load(
    h: &HostClient,
    plan: &Plan,
    allowed: &BTreeSet<String>,
    page: usize,
    saved: Option<u64>,
) -> Result<Inputs, PluginFault> {
    let ids: Vec<_> = plan
        .rows
        .keys()
        .filter(|id| allowed.contains(*id))
        .cloned()
        .collect();
    let page = page.min(ids.len().saturating_sub(1) / SIZE);
    let batch = if saved.is_some() {
        Some(comparison::view(h, saved).await?)
    } else {
        None
    };
    let mut accounts = Vec::new();
    for id in ids.iter().skip(page * SIZE).take(SIZE) {
        let (data, rev) = host::get::<Packed>(h, &key(id)).await?;
        let book = if rev.is_some() {
            data.unpack()?
        } else {
            Default::default()
        };
        let previous = book
            .entries
            .iter()
            .rfind(|e| !e.manual)
            .map(|e| (e.method, e.replacement));
        accounts.push(Account {
            id: id.clone(),
            timing: data.timing()?,
            index: book.index,
            replacement: batch.as_ref().and_then(|v| v.replacement(id)),
            previous,
        });
    }
    Ok(Inputs {
        ids,
        page,
        accounts,
    })
}

// 模拟下一预算日落入的所有执行点。跨日长窗只计入实际选中时间所在的那一天。
fn estimate(plan: &Plan, calendar: &Calendar, ids: &[String], day: i64) -> usize {
    let mut total = 0;
    for id in ids {
        let mut timing = Timing::default();
        let mut w = Window::at(day, plan.config.interval);
        while w.start < day + DAY {
            if let Some(at) = calendar.schedule(plan, id, w, timing) {
                total += usize::from((day..day + DAY).contains(&at));
                timing = Timing {
                    ready: at + HOUR,
                    automatic: at,
                };
            }
            w = Window::at(w.end, plan.config.interval);
        }
    }
    total
}

pub fn project(plan: &Plan, now: i64, data: Inputs) -> Forecast {
    let c = &plan.config;
    let first = Window::at(now, c.interval);
    let day = Window::at(now, 24).end;
    let windows = std::array::from_fn::<_, COUNT, _>(|i| {
        Window::at(
            first.start + i as i64 * (first.end - first.start),
            c.interval,
        )
    });
    let end = windows[COUNT - 1]
        .end
        .max(Window::at(day + DAY - 1, c.interval).end);
    let calendar = Calendar::new(plan, first.start, end);
    let columns = windows
        .iter()
        .map(|w| Column {
            start: w.start,
            end: w.end,
            method: (c.inspection_mode == InspectionMode::Global).then(|| w.method(c, 0)),
        })
        .collect();
    let rows = data
        .accounts
        .into_iter()
        .map(|mut a| {
            let mut cells = Vec::new();
            // 仅试算时模拟从现在启用，避免把已经过去的时刻误报为待执行。
            if !c.automatic {
                a.timing.ready = a.timing.ready.max(now);
            }
            for w in windows {
                if a.timing.automatic >= w.start {
                    cells.push(Cell {
                        state: "used",
                        at: Some(a.timing.automatic),
                        method: a.previous.map(|v| v.0),
                        replacement: a.previous.is_some_and(|v| v.1),
                    });
                    continue;
                }
                let Some(at) = calendar
                    .schedule(plan, &a.id, w, a.timing)
                    .and_then(|t| calendar.after(&a.id, w, t.max(now)))
                else {
                    let state = if calendar.after(&a.id, w, now.max(w.start)).is_none() {
                        "rest"
                    } else {
                        "cooldown"
                    };
                    cells.push(Cell::empty(state));
                    continue;
                };
                let forced = a.replacement.take().filter(|(_, until)| at < *until);
                let method = forced.map_or_else(|| w.method(c, a.index), |(m, _)| m);
                cells.push(Cell {
                    state: if at == now { "due" } else { "planned" },
                    at: Some(at),
                    method: Some(method),
                    replacement: forced.is_some(),
                });
                // 已到期但宿主尚未认领时，按下一个维护分钟估计后窗的最早可用时间。
                let predicted = if at == now {
                    ((at + 59_999) / 60_000 * 60_000).min(w.end - 1)
                } else {
                    at
                };
                a.timing = Timing {
                    ready: predicted + HOUR,
                    automatic: at,
                };
                if forced.is_none() && c.inspection_mode == InspectionMode::Individual {
                    a.index = a.index.wrapping_add(1);
                }
            }
            Row {
                breaks: calendar.breaks(&a.id).to_vec(),
                id: a.id,
                cells,
            }
        })
        .collect();
    Forecast {
        total: data.ids.len(),
        page: data.page,
        estimate: estimate(plan, &calendar, &data.ids, day),
        columns,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Config;
    fn pool() -> Plan {
        Plan::default().update(
            Config {
                automatic: true,
                rotation: true,
                ..Config::default()
            },
            &BTreeSet::from(["a".to_string(), "b".to_string(), "c".to_string()]),
            DAY,
        )
    }
    fn account() -> Account {
        Account {
            id: "b".into(),
            timing: Timing::default(),
            index: 0,
            replacement: None,
            previous: None,
        }
    }
    fn run(plan: &Plan, a: Account) -> Forecast {
        project(
            plan,
            DAY,
            Inputs {
                ids: plan.ids(),
                page: 0,
                accounts: vec![a],
            },
        )
    }
    #[test]
    fn counts_partial_shifts_and_respects_no_rotation() {
        let mut p = pool();
        assert_eq!(run(&p, account()).estimate, 12);
        let mut json = serde_json::to_value(&p).unwrap();
        for row in json["rows"].as_object_mut().unwrap().values_mut() {
            row["first"] = serde_json::json!(row["first"].as_i64().unwrap() + 2 * HOUR);
        }
        p = serde_json::from_value(json).unwrap();
        assert_eq!(run(&p, account()).estimate, 15);
        p.config.rotation = false;
        assert_eq!(run(&p, account()).estimate, 18);
    }
    #[test]
    fn next_comparison_substitutes_once_and_skips_occupied_slots() {
        let mut p = pool();
        p.config.rotation = false;
        p.config.inspection_mode = InspectionMode::Individual;
        let f = run(
            &p,
            Account {
                timing: Timing {
                    automatic: DAY,
                    ready: DAY + HOUR,
                },
                previous: Some((Method::Candy, false)),
                replacement: Some((Method::Paths, DAY * 2)),
                ..account()
            },
        );
        let cells = &f.rows[0].cells;
        assert_eq!(cells[0].state, "used");
        assert!(cells[1].replacement);
        assert_eq!(cells[1].method, Some(Method::Paths));
        assert_eq!(cells[2].method, Some(Method::Candy));
        assert_eq!(cells[3].method, Some(Method::Ding));
        assert!(
            cells
                .windows(2)
                .all(|s| s[1].at.unwrap() - s[0].at.unwrap() >= HOUR)
        );
    }
}
