import type { Method, WindowRange } from '@/api/modules/manager'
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

export function useWindowColumns() {
  const width = ref(window.innerWidth)
  function resize() {
    width.value = window.innerWidth
  }
  window.addEventListener('resize', resize)
  onUnmounted(() => window.removeEventListener('resize', resize))
  return computed(() => width.value >= 1000 ? 6 : width.value >= 780 ? 4 : width.value >= 560 ? 3 : width.value >= 365 ? 2 : 1)
}
