<script setup lang="ts">
import type { Bucket, LimitEdit, QuotaRow } from '@/api/modules/manager'
import { ZButton } from '@codex-proxy/ui'
import { ArrowRight, RefreshCw } from '@lucide/vue'
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { manager } from '@/api/modules/manager'
import { dutySnapshot, quotaImpact } from './duty'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ groups: Record<string, string> }>()
const emit = defineEmits<{ busy: [value: boolean], changed: [] }>()
const rows = ref<QuotaRow[]>([])
const group = ref('')
const search = ref('')
const picked = ref<string[]>([])
const review = ref(false)
const snapshot = ref<ReturnType<typeof dutySnapshot>>()
const saving = ref(false)
const loading = ref(false)
const error = ref('')
const notice = ref('')
const windows = [{ id: 'short', name: '5 小时' }, { id: 'week', name: '周' }] as const
type WindowKey = typeof windows[number]['id']
interface Setting { mode: 'keep' | 'clear' | 'set', value: number | '' }
const form = reactive<Record<WindowKey, Setting>>({ short: { mode: 'keep', value: '' }, week: { mode: 'keep', value: '' } })
const groupIds = computed(() => [...new Set(rows.value.flatMap(a => a.groups))].sort((a, b) => (props.groups[a] ?? a).localeCompare(props.groups[b] ?? b, 'zh-CN')))
const filtered = computed(() => rows.value.filter(a => (!group.value || a.groups.includes(group.value)) && a.name.toLowerCase().includes(search.value.trim().toLowerCase())))
const available = (a: QuotaRow) => a.enabled && (a.short || a.week)
const eligible = computed(() => filtered.value.filter(available))
const invalid = computed(() => windows.some(({ id }) => {
  const { mode, value } = form[id]
  return mode === 'set' && (!Number.isInteger(value) || Number(value) < 1 || Number(value) > 100)
}))
function edit(id: WindowKey): LimitEdit {
  const f = form[id]
  return f.mode === 'set' ? { set: Number(f.value) } : f.mode
}
function target(bucket: Bucket, id: WindowKey) {
  const e = edit(id)
  return e === 'clear' ? null : e === 'keep' || invalid.value ? bucket.limit : e.set
}
function changed(a: QuotaRow, k: WindowKey) {
  const b = a[k]
  return !!b && target(b, k) !== b.limit
}
const selected = computed(() => new Set(picked.value))
const affected = computed(() => eligible.value.filter(a => selected.value.has(a.id) && windows.some(w => changed(a, w.id))))
const risk = computed(() => affected.value.filter(a => windows.some(({ id }) => {
  const b = a[id]
  if (!b || !changed(a, id))
    return false
  const n = target(b, id)
  return n !== null && b.used !== null && !b.stale && b.used >= n
})))
const uncertainUsage = computed(() => affected.value.some(a => windows.some(({ id }) => {
  const b = a[id]
  return b && changed(a, id) && target(b, id) !== null && (b.stale || b.used === null)
})))
const impact = computed(() => snapshot.value && !snapshot.value.unknown && !uncertainUsage.value
  ? quotaImpact(snapshot.value, risk.value)
  : null)
async function preview() {
  const original = affected.value
  loading.value = true
  error.value = ''
  notice.value = ''
  snapshot.value = undefined
  try {
    // 重新读取额度与已保存的排班。草稿、模拟账号和其他管理页的变化不能混入本次估算。
    const [fresh, saved] = await Promise.all([manager.quotas(), manager.overview().catch(() => null)])
    rows.value = fresh
    if (original.length !== affected.value.length || original.some(a => !affected.value.some(b => b.id === a.id && b.stamp === a.stamp))) {
      resetSelection()
      error.value = '账号或配置已变化，请重新选择。'
      return
    }
    if (saved?.revision && Object.keys(saved.current.ranges).length)
      snapshot.value = dutySnapshot(saved)
    review.value = true
  }
  catch (e) {
    error.value = String(e)
  }
  finally {
    loading.value = false
  }
}
function limit(n: number | null) {
  return n === null ? '不限' : `${n}%`
}
function resetSelection() {
  picked.value = []
  review.value = false
}
watch([group, search], resetSelection)
async function load() {
  loading.value = true
  error.value = ''
  notice.value = ''
  resetSelection()
  try {
    rows.value = await manager.quotas()
    if (!groupIds.value.includes(group.value))
      group.value = ''
  }
  catch (e) {
    rows.value = []
    error.value = String(e)
  }
  finally {
    loading.value = false
  }
}
onMounted(load)
async function submit() {
  if (!review.value || saving.value || invalid.value || !affected.value.length)
    return
  saving.value = true
  emit('busy', true)
  error.value = ''
  notice.value = ''
  try {
    const targets = Object.fromEntries(affected.value.map(a => [a.id, a.stamp]))
    const result = await manager.applyQuota({ targets, short: edit('short'), week: edit('week') })
    const uncertain = affected.value.filter(a => result.unconfirmed.includes(a.id)).map(a => a.name)
    for (const { id } of windows)
      form[id] = { mode: 'keep', value: '' }
    await load()
    notice.value = `已更新 ${result.applied.length} 个账号`
    if (uncertain.length)
      error.value = `${error.value} 以下账号未确认写入，请核对 CPR 额度设置后再操作：${uncertain.join('、')}`
  }
  catch (e) {
    resetSelection()
    error.value = `${String(e)}。请刷新额度并核对当前设置。`
  }
  finally {
    saving.value = false
    emit('busy', false)
    emit('changed')
  }
}
</script>

<template>
  <section class="quota-tools">
    <div class="line">
      <h2>
        批量调整额度上限<HelpTip label="批量调整额度上限">
          直接修改 CPR 账号的调度上限，独立于轮休范围。使用率达到任一上限，宿主会暂停新请求。仅处理已识别的通用额度窗口，保留其他窗口和预热设置。使用率来自宿主快照。
        </HelpTip>
      </h2>
      <ZButton v-if="!review" :disabled="loading || saving" @click="load">
        <RefreshCw :size="14" />刷新额度
      </ZButton>
    </div>
    <fieldset :disabled="loading" class="limits">
      <div v-for="w in windows" :key="w.id" class="limit">
        <b>{{ w.name }}额度上限</b>
        <div class="actions">
          <select v-model="form[w.id].mode" :aria-label="`${w.name}额度操作`" :disabled="review || saving">
            <option value="keep">
              保持不变
            </option>
            <option value="set">
              设为
            </option>
            <option value="clear">
              解除上限
            </option>
          </select>
          <template v-if="form[w.id].mode === 'set'">
            <input v-model.number="form[w.id].value" :aria-label="`${w.name}额度百分比`" :disabled="review || saving" type="number" min="1" max="100" step="1" placeholder="1–100">%
          </template>
        </div>
      </div>
    </fieldset>
    <div v-if="invalid || error" role="alert" class="hint">
      {{ error || '上限需为 1 至 100 的整数。' }}
    </div>
    <p v-if="notice" class="positive" role="status">
      {{ notice }}
    </p>
    <div class="line">
      <fieldset v-if="!review" class="controls" :disabled="loading">
        <select v-model="group" aria-label="按分组筛选" :disabled="loading || saving">
          <option value="">
            全部分组
          </option>
          <option v-for="id in groupIds" :key="id" :value="id">
            {{ groups[id] || id }}
          </option>
        </select>
        <input v-model="search" type="search" aria-label="搜索账号" placeholder="搜索账号" :disabled="loading || saving">
      </fieldset>
      <b v-else>确认变更 · {{ affected.length }} 个账号</b>
      <div class="actions">
        <template v-if="review">
          <button :disabled="saving" @click="review = false">
            返回修改
          </button>
          <ZButton type="primary" class="save" :disabled="saving || !affected.length" @click="submit">
            {{ saving ? '正在应用…' : '确认写入 CPR' }}
          </ZButton>
        </template>
        <template v-else>
          <small>已选 {{ picked.length }} / {{ eligible.length }} 个可操作账号</small>
          <ZButton type="primary" class="save" :disabled="loading || saving || invalid || !affected.length" @click="preview">
            预览变更（{{ affected.length }}）
          </ZButton>
        </template>
      </div>
    </div>
    <div v-if="review && risk.length" class="hint">
      按最近用量，{{ risk.length }} 个账号已达到新上限，应用后可能暂停接收新请求。{{ risk.map(a => a.name).join('、') }}
    </div>
    <div v-if="review && snapshot" class="controls">
      <b>值班影响<HelpTip label="值班影响">仅统计已保存排班中当前可用的值班账号。每个账号最多扣减一次，不预判解除限制后恢复或临时补位。</HelpTip></b>
      <span v-if="impact">预计可用 {{ impact.before }} → {{ impact.after }} 个<span v-if="impact.before && !impact.after"> · 当前值班账号可能全部不可用</span></span>
      <span v-else>账号状态或用量不完整，暂无法估算</span>
    </div>
    <p v-if="loading" class="muted">
      正在读取账号额度…
    </p>
    <div v-else-if="filtered.length" class="scroll">
      <table>
        <thead>
          <tr>
            <th v-if="!review" class="pick">
              <input type="checkbox" aria-label="全选当前筛选结果" :checked="!!eligible.length && picked.length === eligible.length" :indeterminate="picked.length > 0 && picked.length < eligible.length" :disabled="!eligible.length" @change="picked = ($event.target as HTMLInputElement).checked ? eligible.map(a => a.id) : []">
            </th>
            <th>账号</th>
            <th v-for="w in windows" :key="w.id">
              {{ w.name }}额度 <small>已用 / 上限</small>
            </th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="a in review ? affected : filtered" :key="a.id" :class="{ muted: !available(a) }">
            <td v-if="!review" class="pick">
              <input v-model="picked" type="checkbox" :value="a.id" :aria-label="a.name" :disabled="!available(a)">
            </td>
            <td :title="a.id">
              {{ a.name || a.id }} <small v-if="!a.enabled">已停用</small>
            </td>
            <td v-for="{ id } in windows" :key="id">
              <div v-if="a[id]" class="values">
                <small>{{ a[id].used == null ? '—' : `${Number(a[id].used.toFixed(1))}%` }} /</small>
                {{ limit(a[id].limit) }}
                <b v-if="selected.has(a.id) && changed(a, id)"><ArrowRight :size="14" />{{ limit(target(a[id], id)) }}</b>
              </div>
              <small v-else>无可用窗口</small>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
    <p v-else-if="!error" class="muted">
      未找到匹配的 OpenAI OAuth 账号。
    </p>
    <div v-if="filtered.length && !eligible.length" class="hint">
      没有可调整的账号。请检查账号启用状态及 CPR 是否已取得通用额度窗口。
    </div>
  </section>
</template>

<style scoped>
.limits {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}
.limit {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px;
  border: 1px solid var(--edge);
  border-radius: 9px;
  padding: 14px;
}
.scroll {
  min-width: 0;
  overflow: auto;
  max-height: 60vh;
}
table {
  border-spacing: 0;
  width: 100%;
  font-size: 13px;
  text-align: left;
}
th,
td {
  border-bottom: 1px solid var(--edge);
  padding: 12px;
  overflow-wrap: anywhere;
}
th {
  position: sticky;
  top: 0;
  background: var(--panel);
}
.pick {
  width: 38px;
}
.values,
.values b {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}
.values b {
  color: var(--brand);
}
@media (max-width: 720px) {
  .limits {
    grid-template-columns: 1fr;
  }
  th,
  td {
    padding: 10px 4px;
  }
  .pick {
    width: 24px;
  }
  th small {
    display: block;
  }
}
</style>
