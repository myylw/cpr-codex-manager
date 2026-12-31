import type { Days, Gap, Sample } from '@/api/modules/manager'

const HOUR = 3600000
const DAY = 24 * HOUR
const offset = 8 * HOUR
export const resolution = { 1: 1, 2: 2, 7: 6, 14: 12, 30: 24 } as const
const priority = { error: 6, miss: 5, unknown: 4, running: 3, skipped: 2, pass: 1 }
export const gapLabels = {
  rest: '轮休',
  quota: '额度受限',
  rate: '限流中',
  host: '宿主限制',
  access: '未授权',
  budget: '巡检预算不足',
  cooldown: '冷却中',
  missed: '缺测',
}
export interface Cell {
  start: number
  end: number
  samples: Sample[]
  gaps: Gap[]
  peak?: Sample
  passed: number
  judged: number
  issue: boolean
}

// 固定时标按 UTC+8 锚定。较长的历史窗口保留原边界，避免 3 小时被切成两个 2 小时。
// 每个样本只属于一格。部分窗口超出可视范围时，仅展示范围内的真实请求。
export function buildTimeline(entries: Sample[], gaps: Gap[], now: number, days: Days) {
  const start = now - days * DAY
  const width = resolution[days] * HOUR
  const edges = new Set([start, now])
  for (let t = Math.floor((start + offset) / width + 1) * width - offset; t < now; t += width)
    edges.add(t)
  const spans: [number, number][] = []
  for (const s of entries) {
    if (s.window)
      spans.push([s.window[0], s.window[0] + s.window[1] * HOUR])
  }
  for (const [a, b] of gaps)
    spans.push([a, b])
  for (const [a, b] of spans) {
    if (b - a < width || a >= now || b <= start)
      continue
    for (const t of edges) {
      if (a < t && t < b && t > start && t < now)
        edges.delete(t)
    }
  }
  for (const [a, b] of spans) {
    if (b - a >= width && a < now && b > start) {
      edges.add(Math.max(a, start))
      edges.add(Math.min(b, now))
    }
  }
  const cuts = [...edges].sort((a, b) => a - b)
  const cells: Cell[] = cuts.slice(1).map((end, i) => ({
    start: cuts[i]!,
    end,
    samples: [],
    gaps: [],
    passed: 0,
    judged: 0,
    issue: false,
  }))
  for (const s of entries) {
    if (s.at <= start || s.at > now)
      continue
    const c = cells.find(c => s.at < c.end) ?? cells.at(-1)!
    c.samples.push(s)
    if (!c.peak || priority[s.status] >= priority[c.peak.status])
      c.peak = s
    if (s.status === 'pass')
      c.passed++
    if (s.status === 'pass' || s.status === 'miss')
      c.judged++
    if (s.status === 'error' || s.status === 'unknown' || s.status === 'skipped')
      c.issue = true
  }
  for (const gap of gaps) {
    for (const c of cells) {
      if (gap[1] > c.start && gap[0] < c.end)
        c.gaps.push(gap)
    }
  }
  return cells
}

// 纯色只表示有判定的样本。请求失败与证据不足另做标记，不拉低通过率。
export function shade(c: Cell) {
  if (!c.judged)
    return undefined
  const share = c.passed / c.judged
  if (share === 1)
    return 'var(--on)'
  if (share === 0)
    return 'var(--poor)'
  return `color-mix(in oklch, var(--middle), var(${share >= 0.5 ? '--on' : '--poor'}) ${Math.abs(share - 0.5) * 200}%)`
}

// 历史明细接口按左开右闭查询，单次最多 24 小时。长周期中手动记录也可单独取回。
export function detailRanges(samples: Sample[]) {
  const chunks: [number, number][] = []
  for (const { at } of samples) {
    const part = chunks.at(-1)
    if (!part || at - part[0] > DAY)
      chunks.push([at - 1, at])
    else
      part[1] = at
  }
  return chunks
}
