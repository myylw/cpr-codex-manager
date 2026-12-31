<script setup lang="ts">
import type { Cell } from './historyTimeline'
import type { Days, Entry, History, Method, Overview, Sample } from '@/api/modules/manager'
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { hour, labels, manager, outcomes, time } from '@/api/modules/manager'
import HelpTip from './HelpTip.vue'
import HistoryStrip from './HistoryStrip.vue'
import { buildTimeline, detailRanges, resolution } from './historyTimeline'
import { historyColumns, moment, topic, useWindowColumns, windowRange } from './useWindowColumns'

const props = defineProps<{ saved: Overview, names: Record<string, string>, dirty: boolean, authorized: string[] | null, restricted: string[] }>()
const emit = defineEmits<{ busy: [value: boolean], changed: [] }>()
const page = ref(0)
const ids = computed(() => Object.keys(props.saved.current.ranges))
const visible = computed(() => ids.value.slice(page.value * 10, page.value * 10 + 10))
const ranges = [1, 2, 7, 14, 30] as const
const days = ref<Days>(1)
const step = computed(() => resolution[days.value])
const data = ref<History>()
const method = ref<Method | null>(null)
const same = ref(false)
const issues = ref(false)
const view = ref<'timeline' | 'recent' | 'windows'>('timeline')
const recent = computed(() => view.value === 'recent')
const windows = computed(() => view.value === 'windows')
const columnPage = ref(0)
const width = useWindowColumns()
const groups = computed(() => windows.value ? historyColumns(data.value?.entries ?? {}) : [])
const maxPage = computed(() => Math.max(0, Math.ceil(groups.value.length / width.value) - 1))
const columns = computed(() => {
  const end = groups.value.length - columnPage.value * width.value
  return groups.value.slice(Math.max(0, end - width.value), end)
})
const columnGrid = computed(() => ({ gridTemplateColumns: `repeat(${columns.value.length}, minmax(0, 1fr))` }))
const symbols = { pass: '✓', miss: '×', unknown: '?', error: '!', running: '…', skipped: '–' }
watch(maxPage, p => columnPage.value = Math.min(p, columnPage.value))
watch(width, () => columnPage.value = 0)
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
const scaleLabel = computed(() => {
  const hours = new Set<number>()
  for (const samples of Object.values(data.value?.entries ?? {})) {
    for (const sample of samples) {
      if (sample.window)
        hours.add(sample.window[1])
    }
  }
  for (const gaps of Object.values(data.value?.gaps ?? {})) {
    for (const [a, b] of gaps)
      hours.add((b - a) / hour)
  }
  if (Math.max(...hours) < step.value)
    return step.value === 24 ? '按天汇总' : `每 ${step.value} 小时汇总`
  return hours.size === 1 ? `自动巡检每轮 ${[...hours][0]} 小时` : '按历史巡检周期展示'
})

const confirm = ref('')
const manual = ref<Method>('candy')
const pending = ref('')
const error = ref('')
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
function isOpen(id: string, cell: Cell) {
  const s = selected.value
  return !!s && s.id === id && cell.samples.some(item => item.at === s.at)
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
    const entries: Entry[] = []
    for (const [a, b] of detailRanges(cell.samples)) {
      if (n !== detailSeq)
        return
      entries.push(...await manager.details(id, a, b))
    }
    if (n !== detailSeq)
      return
    details.value = entries.filter(entry => (recent.value || windows.value) ? entry.at === selected.value?.at : cell.samples.some(sample => entry.at === sample.at))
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
  const cells = buildTimeline(entries, data.value?.gaps[id] ?? [], now, days.value)
  const latest = data.value?.latest[id]
  const results = columns.value.map(col => ({ col, result: col.results.get(id) }))
  return { id, cells, entries, results, latest, stats: summarize(entries), reason: blocked(id, now, data.value?.last[id]) }
}))
const displayed = computed(() => issues.value ? rows.value.filter(row => row.entries.some(abnormal)) : rows.value)
function sampleCell(cells: Cell[], sample: Sample) {
  return cells.find(c => c.samples.includes(sample))!
}
let seq = 0
onUnmounted(() => {
  seq++
  detailSeq++
})
async function refresh() {
  const n = ++seq
  try {
    const r = await manager.history(visible.value, days.value, method.value, same.value, windows.value)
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
watch([view, issues, columnPage], () => {
  close()
  confirm.value = ''
})
watch(method, (m) => {
  if (!m)
    same.value = false
})
watch(windows, (v) => {
  if (!v && !method.value)
    same.value = false
})
watch([visible, days, method, same, windows], ([next, d, m, eq, byWindow], [prev, oldDays, oldMethod, oldSame, oldWindow]) => {
  if (prev && oldDays === d && m === oldMethod && eq === oldSame && oldWindow === byWindow && JSON.stringify(next) === JSON.stringify(prev)) {
    void refresh()
    return
  }
  if (page.value > 0 && !next.length)
    page.value = 0
  columnPage.value = 0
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
    if (windows.value) {
      view.value = 'recent'
      await nextTick()
    }
    issues.value = false
    await nextTick()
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
          按已保存的账号范围显示，向前滚动统计，最多保留 30 天。按窗口查看时，只展示本页有自动记录的窗口，按实际题目、执行条件和横评分列。手动检测、本轮加测和旧版记录可在时间轴查看。时间轴按检测时的窗口合并，短窗口按时段汇总，首尾只显示范围内的部分。颜色代表有效判定的符合率，点击查看每次检测。账号下方显示近 30 天内符合筛选的最近有效判定。斜纹是当轮未测，悬停查看维护时观察到的原因。筛选题目和条件时隐藏未测原因。指纹只反映与参考样本的相似程度，单次结果不能证明模型身份。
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
            <label for="cm-same"><input id="cm-same" v-model="same" type="checkbox" :disabled="(!method && !windows) || !saved.config.key || !saved.config.model || !!pending">仅同条件</label>
            <HelpTip label="仅同条件">
              按窗口可直接勾选，其他视图需先选题。按已保存的 Key、请求模型、全局映射、推理强度和题目版本筛选。老记录缺少条件时不计入。筛选不影响实际冷却。
            </HelpTip>
          </div>
          <label for="cm-issues"><input id="cm-issues" v-model="issues" type="checkbox">本页仅异常账号</label>
        </div>
        <div class="range" role="group" aria-label="查看方式">
          <button :aria-pressed="view === 'timeline'" :class="{ chosen: view === 'timeline' }" :disabled="!!pending" @click="view = 'timeline'">
            时间轴
          </button>
          <button :aria-pressed="windows" :class="{ chosen: windows }" :disabled="!!pending" @click="view = 'windows'">
            按窗口
          </button>
          <button :aria-pressed="recent" :class="{ chosen: recent }" :disabled="!!pending" @click="view = 'recent'">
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
          <template v-if="windows">
            {{ groups.length }} 列同题记录 ·
          </template>
          <template v-else-if="!recent">
            {{ scaleLabel }} ·
          </template>本页 {{ data.requests.toLocaleString() }} 次请求 · Token 用量 {{ data.tokens?.toLocaleString() ?? '暂无数据' }}
        </p>
        <label for="cm-manual">手动检测<select id="cm-manual" v-model="manual" :disabled="!!pending"><option v-for="(label, key) in labels" :key="key" :value="key">{{ label }}</option></select></label>
      </div>
      <div v-if="view === 'timeline'" class="legend history-key">
        <span>
          符合率 0% <i class="gradient" /> 100%
          <HelpTip label="时间轴图例">
            色块表示该时段的检测结果。全部偏差显示 ×。有判定的色块若还包含请求失败、证据不足或跳过，额外标 !。额表示额度受限，… 表示本轮待测或检测中。未测不参与符合率。
          </HelpTip>
        </span>
        <span><i class="error" />! 请求失败</span>
        <span><i class="unknown" />? 证据不足</span>
        <span><i class="rest" />轮休</span>
        <span><i class="absent" />未测</span>
        <span><i class="empty" />无记录</span>
        <span v-if="days <= 2">短线为实测时刻</span>
      </div>
      <div v-else class="legend">
        <span v-for="(label, key) in outcomes" :key="key"><i :class="key" />{{ label }}</span><span><i class="empty" />无记录</span>
      </div>
      <div v-if="windows && maxPage" class="pager">
        <button :disabled="columnPage >= maxPage" @click="columnPage++">
          更早时段
        </button>
        <small>第 {{ groups.length - columnPage * width - columns.length + 1 }}–{{ groups.length - columnPage * width }} 列 / 共 {{ groups.length }} 列</small>
        <button :disabled="!columnPage" @click="columnPage--">
          较新时段
        </button>
      </div>
      <p v-if="data && windows && !groups.length" class="muted">
        本页在所选范围内没有按窗口执行的自动巡检。手动检测、本轮加测和旧版记录可在时间轴查看。
      </p>
      <div v-else-if="data" class="timeline">
        <div class="track ticks">
          <span>账号</span>
          <div v-if="recent" class="line">
            <span>近 5 次 · 由旧到新</span><span>所选时间内符合率 / 平均耗时</span>
          </div>
          <div v-else-if="windows" class="window-cells" :style="columnGrid">
            <div v-for="col in columns" :key="col.key" class="window-header">
              <b>{{ col.replacement ? '横评 · ' : '' }}{{ topic(col.method) }}{{ col.split ? ` · 条件 ${col.group + 1}` : '' }}</b>
              <small>{{ windowRange(col) }}</small>
            </div>
          </div>
          <div v-else class="scale">
            <span v-for="i in [24, 18, 12, 6, 0]" :key="i">{{ tick(data.at - i * days * hour) }}</span>
          </div><span>操作</span>
        </div>
        <p v-if="!displayed.length" class="muted">
          本页没有符合筛选条件的账号
        </p>
        <template v-for="row in displayed" :key="row.id">
          <div class="track" :class="{ plotted: view === 'timeline' }">
            <div class="identity">
              <span class="name" :title="row.id">{{ names[row.id] || row.id }}</span>
              <small v-if="row.latest" :title="`最近有效判定 · ${timestamp(row.latest[0])} · ${outcomes[row.latest[1]]}`" :class="{ deviation: row.latest[1] === 'miss' }">
                {{ row.latest[1] === 'pass' ? '✓ 通过' : '× 偏差' }} · {{ moment(row.latest[0], data.at) }}
              </small>
              <small v-else>暂无判定</small>
            </div>
            <div v-if="recent" class="line compact">
              <div class="recent">
                <span v-if="!row.entries.length" class="muted">无记录</span>
                <button v-for="e in row.entries.slice(-5)" :key="e.at" class="cell" :class="e.status" :aria-pressed="selected?.id === row.id && selected.at === e.at" :aria-label="`${names[row.id]} ${timestamp(e.at)} ${labels[e.method]} ${outcomes[e.status]}`" :title="`${timestamp(e.at)} · ${labels[e.method]} · ${outcomes[e.status]}`" @click="show(row.id, sampleCell(row.cells, e), e.at)">
                  {{ symbols[e.status] }}
                </button>
              </div>
              <span>{{ row.stats.rate }} ({{ row.stats.passed }}/{{ row.stats.judged }}) · {{ row.stats.elapsed }}</span>
            </div>
            <div v-else-if="windows" class="window-cells" :style="columnGrid">
              <template v-for="{ col, result } in row.results" :key="col.key">
                <button v-if="result" class="window-result" :class="result.status" :aria-pressed="selected?.id === row.id && selected.at === result.at" :aria-label="`${names[row.id] || row.id} ${timestamp(result.at)} ${labels[result.method]} ${outcomes[result.status]}`" :title="`${timestamp(result.at)} · ${outcomes[result.status]}`" @click="show(row.id, sampleCell(row.cells, result), result.at)">
                  <b>{{ symbols[result.status] }}</b> {{ moment(result.at, col.start) }}
                </button>
                <span v-else class="gap" aria-label="无记录">—</span>
              </template>
            </div>
            <HistoryStrip v-else :cells="row.cells" :name="names[row.id] || row.id" :now="data.at" :selected="selected?.id === row.id ? selected.at : undefined" :ticks="days <= 2" @select="show(row.id, $event)" />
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
            <small>{{ saved.keys.find(k => k.id === detail?.keyId)?.name || (detail.keyId ? '原 Key 已移除' : '未记录 Key') }} · {{ detail.model }}<template v-if="detail.mappedModel && detail.mappedModel !== detail.model"> → {{ detail.mappedModel }}</template> / {{ detail.effort || '默认' }} · {{ detail.replacement ? '下轮同题' : detail.manual ? '手动' : '自动' }}<template v-if="detail.window"> · {{ detail.window[1] }} 小时窗口</template> · {{ detail.elapsed }} ms · 输入 {{ detail.usage.input_tokens ?? '—' }} / 输出 {{ detail.usage.output_tokens ?? '—' }} · {{ detail.version }}</small>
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
section {
  --poor: #d94c57;
  --middle: #d69425;
  --missing:
    repeating-linear-gradient(125deg, transparent 0 3px, color-mix(in srgb, var(--muted) 38%, transparent) 3px 5px),
    var(--edge);
}
.history-key i.gradient {
  width: 76px;
  background: linear-gradient(to right in oklch, var(--poor), var(--middle), var(--on));
}
.history-key i.absent {
  background: var(--missing);
}
.identity {
  display: grid;
  min-width: 0;
  gap: 2px;
}
.identity small {
  font-size: 12px;
}
.deviation {
  color: color-mix(in srgb, var(--poor) 80%, var(--fg));
}
@media (max-width: 650px) {
  .track.plotted {
    grid-template-columns: minmax(0, 1fr) auto;
  }
  .plotted .identity {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    align-items: baseline;
  }
  .plotted .ribbon {
    grid-column: 1 / -1;
    grid-row: 2;
  }
  .plotted .action {
    grid-column: 2;
    grid-row: 1;
  }
  .track.ticks:has(.scale) {
    grid-template-columns: 1fr;
  }
  .track.ticks:has(.scale) > span {
    display: none;
  }
}

.window-cells {
  display: grid;
  align-items: stretch;
  text-align: center;
  gap: 6px;
}
.window-header {
  color: var(--fg);
  overflow-wrap: anywhere;
}
.window-header small {
  display: block;
  font-size: 12px;
}
.window-result,
.gap {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  padding: 5px 2px;
  font-size: 13px;
  border: 0;
  border-radius: 6px;
  min-height: 30px;
  background: color-mix(in srgb, var(--cell, var(--edge)) 14%, var(--panel));
}
.window-result b {
  font-size: 14px;
  font-weight: 700;
  color: color-mix(in srgb, var(--cell) 76%, var(--fg));
}
.window-result[aria-pressed='true'] {
  outline: 2px solid var(--cell);
}
.gap {
  color: var(--muted);
}
@media (max-width: 720px) {
  .window-cells {
    gap: 3px;
  }
  .window-result {
    font-size: 12px;
    gap: 2px;
  }
}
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
