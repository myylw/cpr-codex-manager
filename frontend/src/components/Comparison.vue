<script setup lang="ts">
import type { Batch, CompareMode, Comparison, Method, Overview } from '@/api/modules/manager'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { labels, manager, outcomes, time } from '@/api/modules/manager'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ saved: Overview, names: Record<string, string>, authorized: string[] | null, dirty: boolean }>()
const emit = defineEmits<{ busy: [v: boolean], complete: [], changed: [] }>()
const open = ref(false)
const editing = ref(false)
const waiting = ref(false)
const error = ref('')
const batch = ref<Batch | null>(null)
const preview = ref<Comparison>()
const mode = ref<CompareMode>('now')
const method = ref<Method>('candy')
const picked = ref<string[]>([])
const members = computed(() => Object.keys(props.saved.current.ranges))
const stats = { ...outcomes, waiting: '等待中' }
const display = computed(() => editing.value ? preview.value?.batch : batch.value)
const rows = computed(() => Object.entries(display.value?.rows ?? {}))
const active = computed(() => Object.values(batch.value?.rows ?? {}).some(r => ['waiting', 'running'].includes(r.status)))
const queued = computed(() => rows.value.filter(([, r]) => r.status === 'waiting').map(([id]) => id))
const done = computed(() => rows.value.filter(([, r]) => !['waiting', 'running'].includes(r.status)).length)
const passed = computed(() => rows.value.filter(([, r]) => r.status === 'pass').length)
const skipped = computed(() => rows.value.filter(([, r]) => r.status === 'skipped').length)
const disabled = computed(() => !props.saved.revision || !props.saved.config.model || !props.authorized?.length || props.dirty || waiting.value)
const candidates = computed(() => members.value.filter(id => props.authorized?.includes(id)))
function date(at: number) {
  const d = new Date(at)
  return `${d.getMonth() + 1}/${d.getDate()} ${time(at)}`
}
let sequence = 0
let timer = 0
function edit() {
  mode.value = props.saved.config.automatic ? 'next' : 'now'
  picked.value = []
  method.value = 'candy'
  preview.value = undefined
  editing.value = true
  open.value = true
  error.value = ''
}
async function reload() {
  if (waiting.value)
    return
  const n = ++sequence
  try {
    const current = await manager.comparison()
    if (n !== sequence)
      return
    const prior = active.value
    batch.value = current.batch
    if (active.value && editing.value) {
      preview.value = undefined
      editing.value = false
    }
    if (prior && !active.value)
      emit('complete')
    error.value = ''
  }
  catch (e) {
    if (n === sequence)
      error.value = String(e)
  }
}
watch(() => props.saved.revision, () => {
  preview.value = undefined
  editing.value = false
  picked.value = []
  void reload()
})
onMounted(() => {
  void reload()
  timer = window.setInterval(() => {
    if (!document.hidden && active.value && !waiting.value)
      void reload()
  }, 5000)
})
onUnmounted(() => {
  sequence++
  window.clearInterval(timer)
})
async function action(kind: 'preview' | 'start' | 'stop') {
  if (waiting.value || (kind !== 'stop' && disabled.value))
    return
  const revision = props.saved.revision
  if (!revision)
    return
  ++sequence
  waiting.value = true
  emit('busy', true)
  error.value = ''
  try {
    const draft = { revision, mode: mode.value, method: method.value, ids: picked.value }
    if (kind === 'preview') {
      preview.value = await manager.comparePreview(draft)
    }
    else if (kind === 'start' && preview.value?.batch) {
      const result = await manager.compareStart({ ...draft, ids: queued.value, target: preview.value.batch.target, serial: preview.value.serial })
      batch.value = result.batch
      emit('changed')
      preview.value = undefined
      editing.value = false
    }
    else if (kind === 'stop' && batch.value) {
      batch.value = (await manager.stop(batch.value.id)).batch
      emit('changed')
    }
  }
  catch (e) {
    error.value = String(e)
    preview.value = undefined
  }
  finally {
    waiting.value = false
    emit('busy', false)
  }
}
</script>

<template>
  <section>
    <div class="line">
      <div class="actions">
        <h2>
          同题横评<HelpTip label="同题横评">
            同一 Key、请求模型、推理强度和题目版本，每号独立会话。下轮同题替换各账号下一次可执行的自动巡检，不改变全局窗口节奏或独立轮换进度。等待上限为巡检周期加 24 小时。本轮加测从下次维护开始，最多等待 30 分钟。保存新设置或名单变化会停止等待中的任务。已发出的请求会继续执行。只保留最近一组汇总，单号记录仍保留 30 天。
          </HelpTip>
        </h2>
        <small v-if="batch && !editing">{{ labels[batch.method] }} · 已处理 {{ done }}/{{ rows.length }} · 符合 {{ passed }} · 跳过 {{ skipped }}</small>
        <small v-else-if="!editing">{{ !saved.config.key || !saved.config.model ? '先配置并保存执行 Key 和模型' : '使用相同条件对比多个账号' }}</small>
      </div>
      <div class="actions">
        <button v-if="!editing && batch" :disabled="waiting" :aria-expanded="open" @click="open = !open; reload()">
          {{ open ? '收起' : '查看进度与结果' }}
        </button>
        <button v-if="!editing && !active" :disabled="disabled" @click="edit">
          新建横评
        </button>
        <button v-if="editing" :disabled="waiting" @click="editing = false; open = false; preview = undefined">
          取消
        </button>
      </div>
    </div>
    <template v-if="open && editing && !preview">
      <div class="controls">
        <label for="cm-compare-method">
          横评题目<select id="cm-compare-method" v-model="method" :disabled="waiting">
            <option v-for="q in saved.questions" :key="q.method" :value="q.method">{{ labels[q.method] }}</option>
          </select>
        </label>
        <label for="cm-compare-mode">
          执行方式<select id="cm-compare-mode" v-model="mode" :disabled="waiting">
            <option value="next" :disabled="!saved.config.automatic">下轮同题{{ !saved.config.automatic ? ' · 需自动巡检' : '' }}</option>
            <option value="now">本轮加测</option>
          </select>
        </label>
        <button :disabled="waiting" @click="picked = picked.length ? [] : candidates.slice(0, 50)">
          {{ picked.length ? '清空选择' : candidates.length > 50 ? '选择前 50 个' : '全选已授权' }}
        </button>
      </div>
      <div class="choices accounts">
        <label v-for="id in members" :key="id" :for="`cm-batch-${id}`">
          <input :id="`cm-batch-${id}`" v-model="picked" type="checkbox" :value="id" :disabled="waiting || !candidates.includes(id) || (picked.length >= 50 && !picked.includes(id))">{{ names[id] }}<small v-if="!candidates.includes(id)">未授权</small>
        </label>
      </div>
      <div class="line">
        <small>{{ mode === 'now' ? '每号最多新增 1 次请求，跳过休息、冷却和宿主限制的账号' : '占用下次自动巡检名额，不增加额外请求' }}</small>
        <button :disabled="disabled || !picked.length" @click="action('preview')">
          预览横评（{{ picked.length }}）
        </button>
      </div>
    </template>
    <template v-if="open && display">
      <div class="line">
        <b>{{ display.mode === 'now' ? '本轮加测' : '下轮同题' }} · {{ labels[display.method] }} {{ display.version }}</b>
        <small>{{ saved.keys.find(k => k.id === display?.keyId)?.name ?? '原 Key' }} · {{ display.model }}{{ display.model === display.target ? '' : ` → ${display.target}` }} · {{ display.effort || '默认强度' }}</small>
      </div>
      <div v-if="preview" class="hint">
        可排入 {{ queued.length }} 个 · 跳过 {{ skipped }} 个 · {{ mode === 'next' ? '替换后续自动巡检，不额外发题' : `最多新增 ${queued.length} 次请求` }}。每个实测账号进入 60 分钟冷却。
      </div>
      <div v-else class="line">
        <small>{{ date(display.createdAt) }} 创建 · {{ active ? `等待截止 ${date(display.expiresAt)}` : '已结束' }}</small>
        <button v-if="active && queued.length" :disabled="waiting" @click="action('stop')">
          停止待测任务
        </button>
      </div>
      <div class="results">
        <div v-for="[id, row] in rows" :key="id" class="result">
          <b>{{ names[id] || '已移除的账号' }}</b>
          <span><i :class="row.status" />{{ stats[row.status] }}</span>
          <small>{{ row.at ? date(row.at) : '' }}{{ row.elapsed ? ` · ${row.elapsed} ms` : '' }} {{ row.note }}</small>
        </div>
      </div>
      <div v-if="preview" class="actions">
        <button :disabled="waiting" @click="preview = undefined">
          返回修改
        </button>
        <button class="save" :disabled="disabled || !queued.length" @click="action('start')">
          确认排入 {{ queued.length }} 个
        </button>
      </div>
    </template>
    <p v-if="error" role="alert">
      {{ error }} <button :disabled="waiting" @click="reload">
        刷新横评
      </button>
    </p>
  </section>
</template>

<style scoped>
.accounts,
.results {
  max-height: 310px;
  overflow: auto;
}
.result {
  display: grid;
  align-items: center;
  grid-template-columns: minmax(95px, 22%) 110px 1fr;
  gap: 10px;
  border-top: 1px solid var(--edge);
  padding: 9px 0;
  overflow-wrap: anywhere;
}
.result i {
  background: var(--cell, var(--edge));
  display: inline-block;
  width: 9px;
  height: 9px;
  margin-right: 6px;
  border-radius: 3px;
}
.waiting {
  background: var(--edge);
}
@media (max-width: 630px) {
  .result {
    grid-template-columns: 1fr auto;
    gap: 2px;
  }
  .result small {
    grid-column: 1 / -1;
  }
}
</style>
