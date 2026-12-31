import type { Method, Sample, WindowRange } from '@/api/modules/manager'
import { computed, onUnmounted, ref } from 'vue'
import { labels, time } from '@/api/modules/manager'

export function topic(method: Method) {
  return method === 'candy' ? '糖果' : labels[method]
}

function day(at: number) {
  const d = new Date(at)
  return `${d.getMonth() + 1}/${d.getDate()}`
}

export function windowRange(w: WindowRange) {
  return `${day(w.start)} ${time(w.start)} – ${day(w.start) === day(w.end) ? '' : `${day(w.end)} `}${time(w.end)}`
}

export function moment(at: number, start: number) {
  return day(at) === day(start) ? time(at) : `${day(at)} ${time(at)}`
}

interface RecordColumn extends WindowRange {
  key: string
  method: Method
  group: number
  replacement: boolean
  split: boolean
  results: Map<string, Sample>
}

// 使用执行时保存的窗口。即使用户改变了周期或题目列表，旧记录也不会被重新分窗。
export function historyColumns(entries: Record<string, Sample[]>) {
  const cols = new Map<string, RecordColumn>()
  const seen = new Map<string, RecordColumn>()
  for (const [id, values] of Object.entries(entries)) {
    for (const e of values) {
      if (!e.window)
        continue
      const [start, hours, group, replacement] = e.window
      const method = e.method
      const slot = [start, hours, method, replacement].join('/')
      const key = `${slot}/${group}`
      if (!cols.has(key)) {
        const prior = seen.get(slot)
        if (prior)
          prior.split = true
        const column = { key, start, end: start + hours * 3600000, method, group, replacement, split: !!prior, results: new Map<string, Sample>() }
        cols.set(key, column)
        seen.set(slot, column)
      }
      cols.get(key)!.results.set(id, e)
    }
  }
  return [...cols.values()].sort((a, b) => a.start - b.start || Number(a.replacement) - Number(b.replacement) || a.key.localeCompare(b.key))
}

export function useWindowColumns() {
  const width = ref(window.innerWidth)
  function resize() {
    width.value = window.innerWidth
  }
  window.addEventListener('resize', resize)
  onUnmounted(() => window.removeEventListener('resize', resize))
  return computed(() => width.value >= 1000 ? 6 : width.value >= 780 ? 4 : width.value >= 560 ? 3 : width.value >= 365 ? 2 : 1)
}
