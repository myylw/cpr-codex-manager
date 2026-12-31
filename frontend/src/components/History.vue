<script setup lang="ts">
import type { Entry, History, Method, Overview } from '@/api/modules/manager'
import { computed, onUnmounted, ref, watch } from 'vue'
import { hour, labels, manager, outcomes, time } from '@/api/modules/manager'

const props = defineProps<{ saved: Overview, names: Record<string, string>, dirty: boolean, authorized: string[] | null }>()
const emit = defineEmits<{ busy: [value: boolean] }>()
const page = ref(0)
const ids = computed(() => Object.keys(props.saved.current.ranges))
const visible = computed(() => ids.value.slice(page.value * 10, page.value * 10 + 10))
const data = ref<History>()
const confirm = ref('')
const selected = ref<{ id: string, at: number }>()
const detail = computed(() => {
  const target = selected.value
  return target && data.value?.entries[target.id]?.find(e => e.at === target.at)
})
function show(id: string, entry?: Entry) {
  if (!entry)
    return
  confirm.value = ''
  selected.value = selected.value?.id === id && selected.value.at === entry.at ? undefined : { id, at: entry.at }
}
function ask(id: string) {
  selected.value = undefined
  confirm.value = confirm.value === id ? '' : id
}
function timestamp(at: number) {
  const day = new Date(at)
  return `${day.getMonth() + 1} 月 ${day.getDate()} 日 ${time(at)}`
}
const manual = ref<Method>('candy')
const pending = ref('')
const error = ref('')

let seq = 0
onUnmounted(() => seq++)
async function refresh() {
  const n = ++seq
  try {
    const r = await manager.history(visible.value)
    if (n === seq) {
      data.value = r
      error.value = ''
    }
  }
  catch (e) {
    if (n === seq)
      error.value = String(e)
  }
}
watch(visible, (next, prev) => {
  if (prev && JSON.stringify(next) === JSON.stringify(prev)) {
    void refresh()
    return
  }
  if (page.value > 0 && !next.length)
    page.value = 0
  data.value = undefined
  selected.value = undefined
  confirm.value = ''
  void refresh()
}, { immediate: true })
watch([manual, () => props.dirty, () => props.saved.revision], () => {
  confirm.value = ''
})
const rows = computed(() => visible.value.map((id) => {
  const entries = data.value?.entries[id] || []
  const now = data.value?.at || Date.now()
  const start = now - 24 * hour
  const cells = Array.from({ length: 24 }, (_, i) => entries.find(e => e.at > start + i * hour && e.at <= start + (i + 1) * hour))
  const latest = entries.at(-1)
  const rest = props.saved.config.rotation && props.saved.current.ranges[id]?.some(([a, b]) => a <= now && now < b)
  const state = props.saved.availability?.[id]
  const reason = props.dirty ? '请先保存' : !state ? '状态待确认' : state.blocked || (!props.saved.config.key || !props.saved.config.model ? '未配置' : !props.authorized?.includes(id) ? '未授权' : rest ? '休息中' : latest && latest.at + hour > now ? `冷却至 ${time(latest.at + hour)}` : '')
  return { id, cells, reason }
}))
const totals = computed(() => {
  const entries = Object.values(data.value?.entries ?? {}).flat()
  const measured = entries.filter(e => e.usage.input_tokens !== null || e.usage.output_tokens !== null)
  return { requests: entries.reduce((s, e) => s + e.requests, 0), tokens: measured.length ? measured.reduce((s, e) => s + (e.usage.input_tokens ?? 0) + (e.usage.output_tokens ?? 0), 0).toLocaleString() : '暂无数据' }
})
async function run(id: string) {
  if (!props.saved.revision || pending.value || props.dirty)
    return
  pending.value = id
  emit('busy', true)
  confirm.value = ''
  try {
    const entry = await manager.inspect(props.saved.revision, id, manual.value)
    selected.value = { id, at: entry.at }
    await refresh()
  }
  catch (e) {
    error.value = String(e)
  }
  finally {
    pending.value = ''
    emit('busy', false)
  }
}
</script>

<template>
  <section>
    <div class="line">
      <h2>过去 24 小时 <small>已保存的账号范围</small></h2><button @click="refresh">
        刷新记录
      </button>
    </div>
    <div v-if="ids.length">
      <div class="line">
        <p class="muted">
          本页共 {{ totals.requests }} 次请求 · Token 用量 {{ totals.tokens }}
        </p>
        <label for="cm-manual">手动检测<select id="cm-manual" v-model="manual" :disabled="!!pending"><option v-for="(label, key) in labels" :key="key" :value="key">{{ label }}</option></select></label>
      </div>
      <div class="legend">
        <span v-for="(label, key) in outcomes" :key="key"><i :class="key" />{{ label }}</span><span><i class="empty" />无记录</span>
      </div>
      <div v-if="data" class="timeline">
        <div class="track ticks">
          <span>账号</span><div class="scale">
            <span v-for="i in [24, 18, 12, 6, 0]" :key="i">{{ time(data.at - i * hour) }}</span>
          </div><span>操作</span>
        </div>
        <template v-for="row in rows" :key="row.id">
          <div class="track">
            <span class="name" :title="row.id">{{ names[row.id] || row.id }}</span>
            <div class="cells">
              <button v-for="(cell, i) in row.cells" :key="i" class="cell" :disabled="!cell" :class="cell?.status || 'empty'" :title="cell ? `${time(cell.at)} ${labels[cell.method]} · ${cell.note}` : '暂无记录'" :aria-label="cell ? `${names[row.id] || row.id} ${timestamp(cell.at)} ${labels[cell.method]} ${outcomes[cell.status]}` : '无记录'" :aria-pressed="!!cell && selected?.id === row.id && selected.at === cell.at" @click="show(row.id, cell)">
                {{ cell ? ({ miss: '×', unknown: '?', error: '!', pass: '', running: '…', skipped: '–' })[cell.status] : '' }}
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
              <b>{{ names[row.id] || row.id }} · {{ timestamp(detail.at) }} · {{ labels[detail.method] }} · {{ outcomes[detail.status] }}</b><button @click="selected = undefined">
                收起
              </button>
            </div>
            <p>{{ detail.note }}</p>
            <small>{{ detail.model }} / {{ detail.effort || '默认' }} · {{ detail.manual ? '手动' : '自动' }} · {{ detail.elapsed }} ms · 输入 {{ detail.usage.input_tokens ?? '—' }} / 输出 {{ detail.usage.output_tokens ?? '—' }} · {{ detail.version }}</small>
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
      <p class="muted">
        每格 1 小时，点有颜色的格子查看记录。指纹仅反映与参考样本的相似程度，单次结果不能证明模型身份。
      </p>
    </div>
    <p v-else class="muted">
      保存包含账号的配置后，可查看记录并手动检测。
    </p>
    <p v-if="error" role="alert">
      {{ error }}
    </p>
  </section>
</template>

<style scoped>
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
