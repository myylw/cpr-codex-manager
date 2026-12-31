import type { Overview } from '@/api/modules/manager'

// 仅描述已保存的计划和同一时刻的 CPR 快照，不把试算、临时补位或请求的模型权限算进去。
export function dutySnapshot(saved: Overview) {
  const { at, ranges } = saved.current
  const states = new Map(Object.entries(ranges).map(([id, spans]) => {
    const rest = saved.config.rotation ? spans.find(([a, b]) => a <= at && at < b) : undefined
    const state = saved.availability?.[id]
    const used = state?.capacity?.usedSlots
    const max = state?.capacity?.totalSlots
    const full = used != null && max != null && max > 0 && used >= max
    const reason = state ? state.blocked || (full ? '并发已满' : '') : '状态未知'
    return [id, { state, rest, reason, label: rest ? '轮休中' : reason || '可用' }] as const
  }))
  const rows = [...states.values()]
  const ready = new Set([...states].filter(([, s]) => !s.rest && !s.reason).map(([id]) => id))
  const onDuty = rows.filter(s => !s.rest)
  return {
    states,
    ready,
    at,
    resting: rows.length - onDuty.length,
    duty: onDuty.length,
    quota: onDuty.filter(s => s.reason === '额度耗尽' || s.reason === '额度暂停').length,
    unknown: onDuty.filter(s => !s.state).length,
  }
}
export type Snapshot = ReturnType<typeof dutySnapshot>

export function quotaImpact(snapshot: Snapshot, risk: { id: string }[]) {
  const remaining = new Set(snapshot.ready)
  for (const row of risk)
    remaining.delete(row.id)
  return { before: snapshot.ready.size, after: remaining.size }
}
