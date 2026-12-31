<script setup lang="ts">
import type { Days, Entry, History, Method, Overview, Sample } from '@/api/modules/manager'
import { computed, onUnmounted, ref, watch } from 'vue'
import { hour, labels, manager, outcomes, time } from '@/api/modules/manager'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ saved: Overview, names: Record<string, string>, dirty: boolean, authorized: string[] | null, restricted: string[] }>()
const emit = defineEmits<{ busy: [value: boolean], changed: [] }>()
const page = ref(0)
const ids = computed(() => Object.keys(props.saved.current.ranges))
const visible = computed(() => ids.value.slice(page.value * 10, page.value * 10 + 10))
const ranges = [1, 2, 7, 14, 30] as const
const days = ref<Days>(1)
const step = computed(() => ({ 1: 1, 2: 2, 7: 6, 14: 12, 30: 24 })[days.value])
const count = computed(() => days.value * 24 / step.value)
const data = ref<History>()
const method = ref<Method | null>(null)
const same = ref(false)
const issues = ref(false)
const recent = ref(false)
const abnormal = (e: Sample) => ['miss', 'unknown', 'error'].includes(e.status)
function summarize(entries: Sample[]) {
  const passed = entries.filter(e => e.status === 'pass').length
  const misses = entries.filter(e => e.status === 'miss').length
  const judged = passed + misses
  const rate = judged ? `${Math.round(passed * 100 / judged)}%` : '—'
  const scored = entries.filter(e => (e.status === 'pass' || e.status === 'miss') && e.elapsed > 0)
  const elapsed = scored.length ? `${(scored.reduce((t, e) => t + e.elapsed, 0) / scored.length / 1000).toFixed(1)} s` : '—'
  return { passed, judged, rate, elapsed, misses, errors: entries.filter(e => e.status === 'error').length, weak: entries.filter(e => e.status === 'unknown').length }
}
const all = computed(() => summarize(Object.values(data.value?.entries ?? {}).flat()))

const confirm = ref('')
const manual = ref<Method>('candy')
const pending = ref('')
const error = ref('')
const priority = { error: 6, miss: 5, unknown: 4, running: 3, skipped: 2, pass: 1 }
interface Cell {
  start: number
  end: number
  peak?: Sample
  samples: Sample[]
}
const selected = ref<{ id: string, at: number }>()
const details = ref<Entry[]>([])
const detail = computed(() => details.value.find(e => e.at === selected.value?.at))
function timestamp(at: number) {
  const day = new Date(at)
  return `${day.getMonth() + 1} 月 ${day.getDate()} 日 ${time(at)}`
}
function tick(at: number) {
  const d = new Date(at)
  return days.value === 1 ? time(at) : `${d.getMonth() + 1}/${d.getDate()}${days.value === 2 ? ` ${time(at)}` : ''}`
}
function describe(cell: Cell) {
  const interval = `${timestamp(cell.start)} – ${timestamp(cell.end)}`
  if (!cell.peak)
    return `${interval} · 无记录`
  const counts = new Map<string, number>()
  for (const e of cell.samples)
    counts.set(e.status, (counts.get(e.status) ?? 0) + 1)
  return `${interval} · ${Array.from(counts, ([k, v]) => `${outcomes[k as Sample['status']]} ${v} 次`).join('、')}`
}
function isOpen(id: string, cell: Cell) {
  const s = selected.value
  return !!s && s.id === id && cell.start < s.at && s.at <= cell.end
}
let detailSeq = 0
function close() {
  detailSeq++
  selected.value = undefined
  details.value = []
}
async function show(id: string, cell: Cell, at?: number) {
  if (!cell.peak)
    return
  if (at === undefined && isOpen(id, cell)) {
    close()
    return
  }
  const n = ++detailSeq
  confirm.value = ''
  error.value = ''
  selected.value = { id, at: at ?? cell.peak.at }
  try {
    const entries = await manager.details(id, cell.start, cell.end)
    if (n !== detailSeq)
      return
    details.value = entries.filter(entry => recent.value ? entry.at === selected.value?.at : cell.samples.some(sample => entry.at === sample.at))
    if (!detail.value)
      close()
  }
  catch (e) {
    if (n === detailSeq) {
      close()
      error.value = String(e)
    }
  }
}
function ask(id: string) {
  close()
  confirm.value = confirm.value === id ? '' : id
}
function blocked(id: string, now: number, latest?: number) {
  const state = props.saved.availability?.[id]
  const config = props.saved.config
  if (props.dirty)
    return '待确认'
  if (!state)
    return '状态待确认'
  if (state.blocked)
    return state.blocked
  if (!config.key || !config.model)
    return '未配置'
  if (!props.authorized)
    return '权限待核实'
  if (!props.authorized.includes(id))
    return props.restricted.includes(id) ? '模型受限' : '未授权'
  if (config.rotation && props.saved.current.ranges[id]?.some(([a, b]) => a <= now && now < b))
    return '休息中'
  if (config.dailyLimit && props.saved.budget.used + (manual.value === 'fingerprint' ? 3 : 1) > config.dailyLimit)
    return '预算不足'
  if (latest && latest + hour > now)
    return `冷却至 ${time(latest + hour)}`
  return ''
}
const rows = computed(() => visible.value.map((id) => {
  const entries = data.value?.entries[id] || []
  const now = data.value?.at || Date.now()
  const start = now - days.value * 24 * hour
  const width = step.value * hour
  const cells: Cell[] = Array.from({ length: count.value }, (_, i) => ({
    start: start + i * width,
    end: start + (i + 1) * width,
    samples: [],
  }))
  // 与服务端一致，左开右闭。相同严重程度时优先打开最新一次。
  for (const e of entries) {
    const c = cells[Math.ceil((e.at - start) / width) - 1]
    if (c) {
      c.samples.push(e)
      if (!c.peak || priority[e.status] >= priority[c.peak.status])
        c.peak = e
    }
  }
  return { id, cells, entries, stats: summarize(entries), reason: blocked(id, now, data.value?.last[id]) }
}))
const displayed = computed(() => issues.value ? rows.value.filter(row => row.entries.some(abnormal)) : rows.value)
function sampleCell(cells: Cell[], sample: Sample) {
  return cells.find(c => c.start < sample.at && sample.at <= c.end)!
}
let seq = 0
onUnmounted(() => {
  seq++
  detailSeq++
})
async function refresh() {
  const n = ++seq
  try {
    const r = await manager.history(visible.value, days.value, method.value, same.value)
    if (n !== seq)
      return
    data.value = r
    error.value = ''
    const s = selected.value
    if (s) {
      const cell = rows.value.find(row => row.id === s.id)?.cells.find(c => isOpen(s.id, c))
      if (cell?.peak)
        await show(s.id, cell, s.at)
      else
        close()
    }
  }
  catch (e) {
    if (n === seq)
      error.value = String(e)
  }
}
watch([recent, issues], () => {
  close()
  confirm.value = ''
})
watch(method, (m) => {
  if (!m)
    same.value = false
})
watch([visible, days, method, same], ([next, d, m, eq], [prev, oldDays, oldMethod, oldSame]) => {
  if (prev && oldDays === d && m === oldMethod && eq === oldSame && JSON.stringify(next) === JSON.stringify(prev)) {
    void refresh()
    return
  }
  if (page.value > 0 && !next.length)
    page.value = 0
  data.value = undefined
  close()
  confirm.value = ''
  error.value = ''
  void refresh()
}, { immediate: true })
watch([manual, () => props.dirty, () => props.saved.revision], () => {
  confirm.value = ''
})
async function run(id: string) {
  if (!props.saved.revision || pending.value || props.dirty)
    return
  pending.value = id
  emit('busy', true)
  confirm.value = ''
  try {
    const entry = await manager.inspect(props.saved.revision, id, manual.value)
    if (method.value && method.value !== entry.method) {
      same.value = false
      method.value = null
    }
    issues.value = false
    details.value = [entry]
    selected.value = { id, at: entry.at }
    await refresh()
  }
  catch (e) {
    error.value = String(e)
  }
  finally {
    pending.value = ''
    emit('busy', false)
    emit('changed')
  }
}
</script>

<template>
  <section>
    <div class="line">
      <h2>
        巡检记录<HelpTip label="巡检记录">
          按已保存的账号范围显示，向前滚动统计，最多保留 30 天。同一格内优先显示请求失败、偏差或证据不足，点击查看每次结果。指纹只反映与参考样本的相似程度，单次结果不能证明模型身份。
        </HelpTip>
      </h2>
      <div class="actions">
        <div class="range" role="group" aria-label="巡检时间范围">
          <button v-for="d in ranges" :key="d" :aria-pressed="days === d" :disabled="!!pending" :class="{ chosen: days === d }" @click="days = d">
            {{ d === 1 ? '24H' : `${d}d` }}
          </button>
        </div>
        <button :disabled="!!pending" @click="refresh">
          刷新记录
        </button>
      </div>
    </div>
    <template v-if="ids.length">
      <div class="line">
        <div class="controls">
          <label for="cm-filter">
            题目<select id="cm-filter" v-model="method" :disabled="!!pending">
              <option :value="null">全部题目</option><option v-for="(name, k) in labels" :key="k" :value="k">{{ name }}</option>
            </select>
          </label>
          <div class="actions">
            <label for="cm-same"><input id="cm-same" v-model="same" type="checkbox" :disabled="!method || !saved.config.key || !saved.config.model || !!pending">仅同条件</label>
            <HelpTip label="仅同条件">
              先选一道题，再按已保存的 Key、请求模型、全局映射、推理强度和题目版本筛选。老记录缺少条件时不计入。筛选不影响实际冷却。
            </HelpTip>
          </div>
          <label for="cm-issues"><input id="cm-issues" v-model="issues" type="checkbox">本页仅异常账号</label>
        </div>
        <div class="range" role="group" aria-label="查看方式">
          <button :aria-pressed="!recent" :class="{ chosen: !recent }" @click="recent = false">
            时间轴
          </button>
          <button :aria-pressed="recent" :class="{ chosen: recent }" @click="recent = true">
            近 5 次
          </button>
        </div>
      </div>
      <div v-if="data" class="metrics">
        <div><small>本页符合率<HelpTip label="符合预期比例">仅统计可判定的样本，分母包含符合预期和偏差。平均耗时取这些样本的有效耗时。异常账号包含偏差、请求失败和证据不足。</HelpTip></small><strong>{{ all.rate }} <small>{{ all.passed }} / {{ all.judged }}</small></strong></div>
        <div><small>偏差</small><strong>{{ all.misses }} 次</strong></div>
        <div><small>请求失败 / 证据不足</small><strong>{{ all.errors }} / {{ all.weak }}</strong></div>
        <div><small>平均耗时</small><strong>{{ all.elapsed }}</strong></div>
      </div>
      <div class="line">
        <p v-if="data" class="muted">
          <template v-if="!recent">
            每格 {{ step }} 小时 ·
          </template>本页 {{ data.requests.toLocaleString() }} 次请求 · Token 用量 {{ data.tokens?.toLocaleString() ?? '暂无数据' }}
        </p>
        <label for="cm-manual">手动检测<select id="cm-manual" v-model="manual" :disabled="!!pending"><option v-for="(label, key) in labels" :key="key" :value="key">{{ label }}</option></select></label>
      </div>
      <div class="legend">
        <span v-for="(label, key) in outcomes" :key="key"><i :class="key" />{{ label }}</span><span><i class="empty" />无记录</span>
      </div>
      <div v-if="data" class="timeline">
        <div class="track ticks">
          <span>账号</span>
          <div v-if="recent" class="line">
            <span>近 5 次 · 由旧到新</span><span>所选时间内符合率 / 平均耗时</span>
          </div>
          <div v-else class="scale">
            <span v-for="i in [24, 18, 12, 6, 0]" :key="i">{{ tick(data.at - i * days * hour) }}</span>
          </div><span>操作</span>
        </div>
        <p v-if="!displayed.length" class="muted">
          本页没有符合筛选条件的账号
        </p>
        <template v-for="row in displayed" :key="row.id">
          <div class="track">
            <span class="name" :title="row.id">{{ names[row.id] || row.id }}</span>
            <div v-if="recent" class="line compact">
              <div class="recent">
                <span v-if="!row.entries.length" class="muted">无记录</span>
                <button v-for="e in row.entries.slice(-5)" :key="e.at" class="cell" :class="e.status" :aria-pressed="selected?.id === row.id && selected.at === e.at" :aria-label="`${names[row.id]} ${timestamp(e.at)} ${labels[e.method]} ${outcomes[e.status]}`" :title="`${timestamp(e.at)} · ${labels[e.method]} · ${outcomes[e.status]}`" @click="show(row.id, sampleCell(row.cells, e), e.at)">
                  {{ { pass: '✓', miss: '×', unknown: '?', error: '!', running: '…', skipped: '–' }[e.status] }}
                </button>
              </div>
              <span>{{ row.stats.rate }} ({{ row.stats.passed }}/{{ row.stats.judged }}) · {{ row.stats.elapsed }}</span>
            </div>
            <div v-else class="cells" :style="{ gridTemplateColumns: `repeat(${count}, minmax(0, 1fr))` }">
              <button v-for="(cell, i) in row.cells" :key="i" class="cell" :disabled="!cell.peak" :class="cell.peak?.status || 'empty'" :title="describe(cell)" :aria-label="`${names[row.id] || row.id} ${describe(cell)}`" :aria-pressed="isOpen(row.id, cell)" @click="show(row.id, cell)">
                {{ cell.peak ? ({ miss: '×', unknown: '?', error: '!', pass: '', running: '…', skipped: '–' })[cell.peak.status] : '' }}
              </button>
            </div>
            <button class="action" :disabled="!!row.reason || !!pending" :aria-expanded="confirm === row.id" @click="ask(row.id)">
              {{ pending === row.id ? '检测中' : row.reason || '检测' }}
            </button>
          </div>

          <div v-if="confirm === row.id" class="line hint">
            <span>使用已保存的 Key 检测 {{ names[row.id] || row.id }} · {{ labels[manual] }}，将消耗{{ manual === 'fingerprint' ? '最多 3 次模型请求' : ' 1 次模型请求' }}，并进入 60 分钟冷却。</span>
            <div class="actions">
              <button @click="confirm = ''">
                取消
              </button><button class="save" @click="run(row.id)">
                确认执行
              </button>
            </div>
          </div>
          <div v-if="selected?.id === row.id && detail" class="note detail" role="status">
            <div class="line">
              <b>{{ names[row.id] || row.id }} · {{ timestamp(detail.at) }} · {{ labels[detail.method] }} · {{ outcomes[detail.status] }}</b>
              <div class="actions">
                <select v-if="details.length > 1" v-model="selected.at" aria-label="该时段的巡检明细">
                  <option v-for="(e, i) in details" :key="e.at" :value="e.at">
                    {{ i + 1 }}/{{ details.length }} · {{ time(e.at) }} · {{ outcomes[e.status] }}
                  </option>
                </select>
                <button @click="close">
                  收起
                </button>
              </div>
            </div>
            <p>{{ detail.note }}</p>
            <small>{{ saved.keys.find(k => k.id === detail?.keyId)?.name || (detail.keyId ? '原 Key 已移除' : '未记录 Key') }} · {{ detail.model }}<template v-if="detail.mappedModel && detail.mappedModel !== detail.model"> → {{ detail.mappedModel }}</template> / {{ detail.effort || '默认' }} · {{ detail.manual ? '手动' : '自动' }} · {{ detail.elapsed }} ms · 输入 {{ detail.usage.input_tokens ?? '—' }} / 输出 {{ detail.usage.output_tokens ?? '—' }} · {{ detail.version }}</small>
          </div>
        </template>
      </div>
      <p v-else-if="!error">
        正在载入记录…
      </p>
      <div v-if="ids.length > 10" class="pager">
        <button :disabled="page === 0 || !!pending" @click="page--">
          上一页
        </button>{{ page + 1 }} / {{ Math.ceil(ids.length / 10) }}<button :disabled="(page + 1) * 10 >= ids.length || !!pending" @click="page++">
          下一页
        </button>
      </div>
    </template>
    <p v-else class="muted">
      保存包含账号的配置后，可查看记录并手动检测。
    </p>
    <p v-if="error" role="alert">
      {{ error }}
    </p>
  </section>
</template>

<style scoped>
.metrics div > small {
  display: inline-flex;
  gap: 2px;
  align-items: center;
  min-height: 26px;
}
.recent {
  display: flex;
  gap: 4px;
}
.recent .cell {
  width: 23px;
  height: 23px;
  font-size: 12px;
  padding: 0;
}
.compact {
  font-variant-numeric: tabular-nums;
}
@media (max-width: 720px) {
  .recent .cell {
    width: 18px;
  }
  .compact {
    font-size: 12px;
  }
}
.range {
  display: inline-flex;
  padding: 3px;
  border: 1px solid var(--edge);
  border-radius: 9px;
}
.range button {
  border: 0;
  font-size: 13px;
  font-weight: 550;
  padding: 5px 12px;
}
.range button:hover {
  color: var(--brand);
}
@media (max-width: 720px) {
  .range button {
    padding: 5px 8px;
  }
  .scale span:nth-child(3) {
    display: none;
  }
}
.cell[aria-pressed='true'] {
  outline: 2px solid var(--fg);
  outline-offset: 1px;
}
.timeline .detail {
  margin: 0;
  color: var(--fg);
}
.detail button {
  font-size: 12px;
  padding: 3px 9px;
}
</style>
