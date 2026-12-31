import request from '../request'

export const styles = [{ id: 'capacity', name: '多号优先', hours: 4 }, { id: 'balanced', name: '平衡', hours: 8 }, { id: 'rest', name: '休息优先', hours: 12 }] as const
export const labels = { candy: '数字题 · 糖果', ding: '叮咚鸡', recurrence: '递推取余', digits: '排列计数', divisors: '因数个数', union: '集合容斥', trace: '程序推演', paths: '格点路径', sudoku: '四宫数独', fingerprint: '完整数字指纹' }
export const outcomes = { pass: '符合预期', miss: '偏差', unknown: '证据不足', error: '请求失败', running: '检测中', skipped: '跳过' }
export type Method = keyof typeof labels
export const modes = { global: '全局同步', individual: '独立轮换', interval: '原有间隔' }
export interface Config {
  rotation: boolean
  backfill: 'strict' | 'available'
  scope: { type: 'all' } | { type: 'groups' | 'fixed', ids: string[] }
  style: typeof styles[number]['id']
  presetVersion: number
  hours: number
  minimum: number | null
  automatic: boolean
  inspectionMode: keyof typeof modes
  dailyLimit: number | null
  interval: number
  key: string
  model: string
  effort: string | null
  methods: Method[]
}
interface Named { id: string, name: string, enabled: boolean }
interface Account extends Named { groups: string[] }
interface Summary { low: number, high: number, duration: number }
export interface Preview extends Summary {
  at: number
  minimum: number
  ranges: Record<string, [number, number][]>
}
export interface Availability {
  scheduled: boolean
  blocked: string | null
  capacity: { usedSlots: number | null, totalSlots: number | null }
  rateLimitedUntil: string | null
  short: Bucket | null
  week: Bucket | null
}
export interface Overview {
  budget: { used: number, resetAt: number }
  questions: { method: Method, version: string, context: string, prompt: string, expected: string }[]
  groups: Record<string, string>
  accounts: Account[]
  availability: Record<string, Availability> | null
  revision: number | null
  config: Config
  keys: Named[]
  sync: number
  current: Preview
}
export interface WindowRange { start: number, end: number }
export interface ForecastCell {
  state: 'planned' | 'rest' | 'used' | 'cooldown' | 'due'
  at: number | null
  method: Method | null
  replacement: boolean
}
export interface Forecast {
  page: number
  total: number
  estimate: number
  columns: (WindowRange & { method: Method | null })[]
  rows: { id: string, cells: ForecastCell[], breaks: [number, number][] }[]
}
export interface Draft { forecastPage?: number, config: Config, revision: number | null, ids: string[], add: number, omit: string | null }
export interface Access { allowed: string[], restricted: string[], target: string | null }
export interface Report { forecast: Forecast | null, access: Access | null, preview: Preview, ids: string[], authorized: string[] | null, styles: Summary[], accounts: Account[] }
export interface Entry {
  at: number
  method: Method
  manual: boolean
  window?: [number, number]
  replacement?: boolean
  keyId?: string
  mappedModel?: string
  model: string
  effort: string | null
  version: string
  status: keyof typeof outcomes
  note: string
  elapsed: number
  requests: number
  usage: { input_tokens: number | null, output_tokens: number | null }
}
// 窗口起点、小时数、本页执行条件编号、是否被「下轮同题」替换。
export type Sample = Pick<Entry, 'at' | 'status' | 'elapsed' | 'method'> & { window?: [number, number, number, boolean] }
export type Days = 1 | 2 | 7 | 14 | 30
export type GapReason = 'rest' | 'quota' | 'rate' | 'host' | 'access' | 'budget' | 'cooldown' | 'missed'
export type Gap = [start: number, end: number, reason: GapReason]
export interface History {
  at: number
  last: Record<string, number>
  latest: Record<string, [number, 'pass' | 'miss']>
  entries: Record<string, Sample[]>
  gaps: Record<string, Gap[]>
  requests: number
  tokens: number | null
}
export type LimitEdit = 'keep' | 'clear' | { set: number }
export interface Bucket { limit: number | null, used: number | null, resetAt: string | null, stale: boolean }
export interface QuotaRow extends Named { stamp: string, groups: string[], short: Bucket | null, week: Bucket | null }
export interface QuotaDraft { targets: Record<string, string>, short: LimitEdit, week: LimitEdit }
export type CompareMode = 'next' | 'now'
export interface Batch {
  id: string
  method: Method
  model: string
  target: string
  keyId: string
  effort: string | null
  version: string
  mode: CompareMode
  createdAt: number
  expiresAt: number
  rows: Record<string, { status: 'waiting' | Entry['status'], note: string, elapsed: number, at: number }>
}
export interface Comparison { batch: Batch | null, serial: number | null }
export interface CompareRequest { revision: number, method: Method, mode: CompareMode, ids: string[], target?: string, serial?: number | null }
export const manager = {
  comparison: () => request<Comparison>('comparison'),
  comparePreview: (d: CompareRequest) => request<Comparison>('compare-preview', d),
  compareStart: (d: CompareRequest) => request<Comparison>('compare-start', d),
  stop: (id: string) => request<Comparison>('compare-stop', { id }),
  models: (key: string) => request<string[]>('models', { key }),
  quotas: () => request<QuotaRow[]>('quotas'),
  applyQuota: (draft: QuotaDraft) => request<{ applied: string[], unconfirmed: string[] }>('quota-apply', draft),
  overview: () => request<Overview>('overview'),
  preview: (d: Draft) => request<Report>('preview', d),
  save: (d: Draft) => request<{ revision: number }>('save', d),
  history: (ids: string[], days: Days, method: Method | null, same: boolean, windows: boolean) => request<History>('history', { ids, days, method, same, windows }),
  details: (id: string, start: number, end: number) => request<Entry[]>('history', { id, start, end }),
  inspect: (revision: number, id: string, method: Method) => request<Entry>('inspect', { revision, id, method }),
}
export const hour = 3600000
export function time(ms: number) {
  const d = new Date(ms)
  return [d.getHours(), d.getMinutes()].map(x => String(x).padStart(2, '0')).join(':')
}
export function duration(ms: number) {
  const m = Math.round(ms / 60000)
  return m % 60 ? `${Math.floor(m / 60)} 时 ${m % 60} 分` : `${m / 60} 小时`
}
export function seats(s: Summary) {
  return s.low === s.high ? String(s.low) : `${s.low}–${s.high}`
}
export function total(ranges: [number, number][]) {
  return ranges.reduce((s, [a, b]) => s + b - a, 0)
}
