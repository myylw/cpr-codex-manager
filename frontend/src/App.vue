<script setup lang="ts">
import type { Config, Draft, Overview, Report } from './api/modules/manager'
import { ZButton, ZConfigProvider } from '@codex-proxy/ui'
import { zhHans } from '@codex-proxy/ui/locale'
import { Activity, Check, Clock3, RefreshCw, Wrench } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { duration, hour, manager, modes, seats, styles, time, total } from './api/modules/manager'
import BudgetMeter from './components/BudgetMeter.vue'
import Comparison from './components/Comparison.vue'
import HelpTip from './components/HelpTip.vue'
import History from './components/History.vue'
import InspectionForecast from './components/InspectionForecast.vue'
import ModelPicker from './components/ModelPicker.vue'
import QuestionBank from './components/QuestionBank.vue'
import QuotaTools from './components/QuotaTools.vue'
import Timeline from './components/Timeline.vue'

const expanded = ref(false)
const catalogRevision = ref(0)
const stale = ref(false)
const saved = ref<Overview>()
const config = ref<Config>()
const report = ref<Report>()
const tab = ref<'rotation' | 'check' | 'tools'>('rotation')
const forecastPage = ref(0)
const forecastRequest = computed(() => tab.value === 'check' && config.value?.inspectionMode !== 'interval' ? forecastPage.value : undefined)
const error = ref('')
const info = ref('')
const pending = ref(false)
const busy = ref(false)
const checking = ref(false)
const add = ref(0)
const omit = ref<string | null>(null)
const selectedKey = computed(() => saved.value?.keys.find(k => k.id === config.value?.key && k.enabled))
const settingsOpen = computed(() => expanded.value || !selectedKey.value || !config.value?.model)
const simulation = computed(() => !!add.value || !!omit.value)
const dirty = computed(() => JSON.stringify(config.value) !== JSON.stringify(saved.value?.config))
const accounts = computed(() => report.value?.accounts ?? saved.value?.accounts ?? [])
const names = computed(() => Object.fromEntries(accounts.value.map(a => [a.id, a.name || a.id])))
const groupSizes = computed(() => {
  const sizes = new Map<string, number>()
  for (const account of accounts.value) {
    for (const group of account.groups)
      sizes.set(group, (sizes.get(group) ?? 0) + Number(account.enabled))
  }
  return sizes
})
const groups = computed(() => {
  const scope = config.value?.scope
  const ids = new Set([...Object.keys(saved.value?.groups ?? {}), ...groupSizes.value.keys()])
  if (scope?.type === 'groups') {
    for (const id of scope.ids)
      ids.add(id)
  }
  return [...ids].sort((a, b) => (saved.value?.groups?.[a] ?? a).localeCompare(saved.value?.groups?.[b] ?? b, 'zh-CN'))
})
const inactive = computed(() => new Set(accounts.value.filter(a => !a.enabled).map(a => a.id)))
const scheduled = computed(() => report.value?.ids.filter(id => saved.value?.availability?.[id]?.scheduled).length ?? 0)
const blocked = computed(() => report.value?.ids.filter(id => saved.value?.availability?.[id]?.blocked).length ?? 0)
const invalid = computed(() => {
  const c = config.value
  if (!c)
    return ''
  if (c.minimum !== null && (!Number.isInteger(c.minimum) || c.minimum < 1 || c.minimum > 500))
    return '至少值班人数应为 1 至 500 的整数'
  if (!Number.isInteger(c.interval) || c.interval < 1 || c.interval > 168)
    return '请填写 1 至 168 之间的整数小时'
  if (c.dailyLimit !== null && (!Number.isInteger(c.dailyLimit) || c.dailyLimit < 1 || c.dailyLimit > 36000))
    return '每日巡检上限应为 1 至 36000 次'
  if (c.automatic && (!c.key || !c.model || !c.methods.length))
    return '自动巡检需要执行 Key、请求模型和至少一种检测方法'
  if (!Number.isInteger(add.value) || add.value < 0 || add.value > 100)
    return '模拟增加数量应为 0 至 100 的整数'
  return ''
})
const estimated = computed(() => {
  const r = report.value
  const c = config.value
  if (!r || !c || !r.authorized || pending.value || invalid.value)
    return null
  if (c.inspectionMode !== 'interval')
    return r.forecast?.estimate ?? null
  if (!c.automatic)
    return null
  return Math.round(r.authorized.reduce((sum, id) => {
    const off = c.rotation ? total(r.preview.ranges[id] ?? []) : 0
    return sum + (24 - off / hour) / c.interval
  }, 0))
})
function setStyle(s: typeof styles[number]) {
  if (config.value)
    Object.assign(config.value, { style: s.id, hours: s.hours, minimum: null })
}
function selectScope(e: Event) {
  const type = (e.target as HTMLSelectElement).value
  if (config.value)
    config.value.scope = type === 'all' ? { type } : { type: type === 'groups' ? 'groups' : 'fixed', ids: [] }
  reset()
}
function reset() {
  add.value = 0
  omit.value = null
}
let generation = 0
let timer: number | undefined
function draft(): Draft {
  return { config: config.value!, revision: saved.value!.revision, ids: report.value?.ids ?? [], add: add.value, omit: omit.value }
}
watch([config, add, omit, catalogRevision, forecastRequest], () => {
  const n = ++generation
  info.value = ''
  error.value = ''
  window.clearTimeout(timer)
  pending.value = false
  if (!config.value || invalid.value)
    return
  pending.value = true
  timer = window.setTimeout(async () => {
    try {
      const r = await manager.preview({ ...draft(), forecastPage: forecastRequest.value })
      if (n === generation)
        report.value = r
    }
    catch (e) {
      if (n === generation)
        error.value = String(e)
    }
    finally {
      if (n === generation)
        pending.value = false
    }
  }, 180)
}, { deep: true, flush: 'sync' })
onUnmounted(() => window.clearTimeout(timer))
async function load(save = false) {
  busy.value = true
  error.value = ''
  info.value = ''
  try {
    if (save)
      await manager.save(draft())
    const data = await manager.overview()
    report.value = undefined
    stale.value = false
    saved.value = data
    if (!data.config.key || !data.config.model || !data.keys.some(k => k.id === data.config.key && k.enabled))
      expanded.value = true
    reset()
    config.value = JSON.parse(JSON.stringify(data.config))
    if (save) {
      expanded.value = !selectedKey.value || !data.config.model
      info.value = '已保存，新的设置已生效'
    }
  }
  catch (e) {
    error.value = String(e)
  }
  finally {
    busy.value = false
  }
}
// 只在没有草稿时跟随后台维护，避免覆盖正在调整的设置。
let polling = false
const refreshable = () => saved.value && !dirty.value && !simulation.value && !busy.value && !pending.value && !checking.value && !document.hidden
const poll = window.setInterval(async () => {
  if (!refreshable() || polling)
    return
  polling = true
  const marker = generation
  try {
    const latest = await manager.overview()
    if (!refreshable() || generation !== marker)
      return
    const preview = await manager.preview({ config: latest.config, revision: latest.revision, ids: [], add: 0, omit: null, forecastPage: forecastRequest.value })
    if (!refreshable() || generation !== marker)
      return
    stale.value = false
    if (JSON.stringify(latest.config) !== JSON.stringify(saved.value?.config)) {
      saved.value = latest
      config.value = JSON.parse(JSON.stringify(latest.config))
    }
    else {
      saved.value = latest
    }
    report.value = preview
  }
  catch {
    stale.value = true
  }
  finally {
    polling = false
  }
}, 60000)
onUnmounted(() => window.clearInterval(poll))
onMounted(() => void load())
</script>

<template>
  <ZConfigProvider :locale="zhHans">
    <main>
      <header class="line">
        <nav>
          <button :disabled="checking" :class="{ chosen: tab === 'rotation' }" @click="tab = 'rotation'">
            <Clock3 :size="16" />智能轮休
          </button>
          <button :disabled="checking" :class="{ chosen: tab === 'check' }" @click="tab = 'check'">
            <Activity :size="16" />模型巡检
          </button>
          <button :disabled="checking || busy" :class="{ chosen: tab === 'tools' }" @click="tab = 'tools'">
            <Wrench :size="16" />快捷工具
          </button>
        </nav>
        <div v-if="tab !== 'tools'" class="actions">
          <small v-if="saved">{{ simulation ? '退出模拟后才能保存' : dirty ? '有未保存的修改' : saved.sync ? `最近维护 ${time(saved.sync)}` : '尚无维护记录' }}</small>
          <ZButton :disabled="busy || checking" @click="load()">
            <RefreshCw :size="14" />{{ dirty ? '放弃修改' : '刷新' }}
          </ZButton>
          <ZButton class="save" type="primary" :disabled="busy || checking || !report || pending || !!invalid || !!error || simulation" @click="load(true)">
            保存设置
          </ZButton>
        </div>
      </header>
      <QuotaTools v-if="tab === 'tools'" :groups="saved?.groups ?? {}" @busy="checking = $event" @changed="!dirty && !simulation && load()" />
      <template v-else>
        <div v-if="error || invalid" class="hint" role="alert">
          {{ error || invalid }}
        </div>
        <p v-if="stale" class="hint">
          自动刷新失败，正在显示上次获取的排班。
        </p>
        <p v-if="info" class="positive" role="status">
          {{ info }}
        </p>
        <fieldset v-if="config && saved" :disabled="busy || checking">
          <section>
            <div class="line">
              <div class="line">
                <b><span id="cm-scope-label">账号范围</span><HelpTip label="账号范围">轮休和巡检共用此范围。停用的账号不参与，重新启用后按原有选择加入。分组和全部账号会自动跟随目录变化。</HelpTip></b>
                <select id="cm-scope" aria-labelledby="cm-scope-label" :value="config.scope.type" @change="selectScope">
                  <option value="all">
                    全部 OpenAI OAuth 账号
                  </option><option value="groups">
                    按分组跟随
                  </option><option value="fixed">
                    固定名单
                  </option>
                </select>
              </div>
              <small>已选 {{ report?.ids.length ?? '—' }} 个已启用账号 · 目录中 {{ inactive.size }} 个已停用</small>
            </div>
            <div v-if="!saved.availability" class="hint">
              无法读取 CPR 账号状态，巡检前会重新核验。
            </div>
            <div v-else-if="(scheduled && config.rotation) || blocked" class="hint">
              <span v-if="scheduled && config.rotation">{{ scheduled }} 个账号也在 CPR 原生排班中，两套排班同时生效。</span>
              <span v-if="blocked">当前 {{ blocked }} 个账号受宿主限制，巡检会跳过。</span>
            </div>
            <div v-if="config.scope.type !== 'all'" class="choices">
              <label v-for="id in config.scope.type === 'groups' ? groups : accounts.map(a => a.id)" :key="id" :for="`cm-member-${id}`">
                <input :id="`cm-member-${id}`" v-model="config.scope.ids" type="checkbox" :value="id"><span v-if="config.scope.type === 'groups'" :title="id">{{ saved.groups?.[id] || id }} <small>· {{ groupSizes.get(id) ?? 0 }} 个已启用</small></span><span v-else :title="id">{{ names[id] || id }}<small v-if="inactive.has(id)"> · 已停用</small></span>
              </label>
              <small v-if="!config.scope.ids.length">未选择成员，空范围不会匹配任何账号。</small>
            </div>
          </section>
          <template v-if="tab === 'rotation'">
            <section>
              <div class="line">
                <h2>
                  轮休策略<HelpTip label="轮休策略">
                    每个预设给出单个账号每天的休息目标。调高最低值班人数可能缩短休息时间。再次选择预设可恢复默认值。
                  </HelpTip>
                </h2><label for="cm-rotation"><input id="cm-rotation" v-model="config.rotation" type="checkbox" class="switch">{{ config.rotation ? '启用轮休' : '轮休关闭' }}</label>
              </div>
              <div class="cards">
                <button v-for="(s, i) in styles" :key="s.id" :class="{ selected: config.style === s.id }" :aria-pressed="config.style === s.id" @click="setStyle(s)">
                  <span class="line"><b>{{ s.name }} <em v-if="s.id === 'balanced'">推荐</em></b><Check v-if="config.style === s.id" :size="16" /></span>
                  <strong><small>每号每天休息</small> {{ s.hours }} 小时</strong>
                  <small v-if="report?.styles[i]">同时值班 {{ seats(report.styles[i]!) }} 个<template v-if="report.styles[i]!.duration < s.hours * hour"> · 每号最多休息 {{ duration(report.styles[i]!.duration) }}</template></small>
                  <small v-if="config.style === s.id && (config.hours !== s.hours || config.minimum !== null)">已微调 · 点此恢复</small>
                </button>
              </div>
              <div class="controls">
                <label for="cm-hours">每号每日休息目标 <input id="cm-hours" v-model.number="config.hours" type="range" min="0" max="16" step="1"><b>{{ config.hours }} 小时</b></label>
                <label for="cm-mode">至少值班<select id="cm-mode" :value="config.minimum === null ? 'auto' : 'manual'" @change="config.minimum = ($event.target as HTMLSelectElement).value === 'auto' ? null : Math.max(1, report?.preview.minimum ?? 1)"><option value="auto">自动跟随人数</option><option value="manual">手动指定</option></select></label>
                <label v-if="config.minimum !== null" for="cm-minimum"><input id="cm-minimum" v-model.number="config.minimum" aria-label="最低人数" type="number" min="1" max="500"> 个账号</label>
                <div class="actions">
                  <label for="cm-backfill">
                    补位策略<select id="cm-backfill" v-model="config.backfill">
                      <option value="strict">严格轮休（推荐）</option>
                      <option value="available">可用性优先</option>
                    </select>
                  </label>
                  <HelpTip label="补位策略">
                    严格轮休时，当班账号都忙或受限也不提前补位。若剩余候选全部被过滤，CPR 可能返回 403。可用性优先时，允许即将结束休息的账号临时补位。两种策略都保留绑定会话和宿主指定账号，不改变排班和额度限制。
                  </HelpTip>
                </div>
              </div>
            </section>
            <section :aria-busy="pending">
              <Timeline v-if="report" :p="report.preview" :names="names" :target="config.hours" :active="config.rotation" :simulated="simulation" :backfill="config.backfill" :saved="saved" :draft="dirty || pending" />
              <p v-else-if="pending">
                正在计算排班…
              </p>
              <p v-if="dirty && saved.revision" class="muted">
                已保存方案 · {{ saved.config.rotation ? `值班 ${seats(saved.current)} 个，每号休息 ${duration(saved.current.duration)}` : '轮休关闭' }}
              </p>
              <div class="controls simulate">
                <b>名单试算<HelpTip label="名单试算">临时增减账号以预览排班变化。试算不会修改真实名单或已保存的策略。</HelpTip></b>
                <label for="cm-add">增加 <input id="cm-add" v-model.number="add" type="number" min="0" max="100"> 个账号</label>
                <label for="cm-omit">临时移出<select id="cm-omit" v-model="omit"><option :value="null">无</option><option v-for="id in report?.ids" :key="id" :value="id">{{ names[id] }}</option></select></label>
                <button v-if="simulation" @click="reset">
                  退出模拟
                </button>
              </div>
            </section>
          </template>
          <section v-else>
            <div class="line">
              <h2>
                检测设置<HelpTip label="检测设置">
                  自动巡检每次轮换一道已选题目，休息时跳过。答错或超时不重试，结果不改变排班。手动和自动共享每号 60 分钟冷却。巡检通过 CPR 发送，沿用账号的代理配置。
                </HelpTip>
              </h2>
              <small v-if="!settingsOpen" class="condition">
                {{ selectedKey?.name }} · {{ config.model }} / {{ config.effort || '默认' }} · {{ config.automatic ? `${modes[config.inspectionMode]} · ${config.interval} 小时${config.inspectionMode === 'interval' ? '间隔' : '窗口'}` : '仅手动' }} · 今日预留 {{ saved.budget.used }}{{ config.dailyLimit ? ` / ${config.dailyLimit}` : '' }} 次
                <template v-if="report && !pending"> · {{ report.authorized ? `授权 ${report.authorized.length}/${report.ids.length}` : '权限待核实' }}</template>
              </small>
              <div class="actions">
                <label v-if="settingsOpen" for="cm-automatic"><input id="cm-automatic" v-model="config.automatic" class="switch" type="checkbox">{{ config.automatic ? '自动巡检开启' : '自动巡检关闭' }}</label>
                <button v-if="selectedKey && config.model" type="button" :aria-expanded="settingsOpen" @click="expanded = !settingsOpen">
                  {{ settingsOpen ? '收起设置' : '展开设置' }}
                </button>
              </div>
            </div>
            <template v-if="settingsOpen">
              <div class="controls">
                <label for="cm-key">执行 Key<select id="cm-key" v-model="config.key"><option value="">请选择</option><option v-for="k in saved.keys" :key="k.id" :value="k.id" :disabled="!k.enabled">{{ k.name }}{{ k.enabled ? '' : ' · 已停用' }}</option></select></label>
                <ModelPicker v-model="config.model" :client-key="config.key" @refresh="catalogRevision++" />
                <label for="cm-effort">推理强度<select id="cm-effort" v-model="config.effort"><option :value="null">默认</option><option v-for="v in ['low', 'medium', 'high', 'xhigh', 'max']" :key="v">{{ v }}</option></select></label>
              </div>
              <div class="controls">
                <div class="actions">
                  <label for="cm-inspection-mode">
                    轮换策略<select id="cm-inspection-mode" v-model="config.inspectionMode">
                      <option value="global">全局同步 · 推荐</option>
                      <option value="individual">独立轮换</option>
                      <option value="interval">原有间隔 · 独立轮换</option>
                    </select>
                  </label>
                  <HelpTip label="轮换策略">
                    全局同步时，所有账号在同一窗口使用同一道题。独立轮换时，每个账号按自己的进度换题。原有间隔保留旧版行为，按上次检测时间推算下次巡检，不使用窗口。
                  </HelpTip>
                </div>
                <div class="actions">
                  <label for="cm-interval">{{ config.inspectionMode === 'interval' ? '巡检间隔' : '窗口长度' }} <input id="cm-interval" v-model.number="config.interval" type="number" min="1" max="168"> 小时</label>
                  <HelpTip label="巡检周期">
                    每个窗口内，每个账号最多自动检测一次，在值班时段内随机错开，前后至少相隔 60 分钟。1 小时窗口为各账号固定分钟偏移。按 UTC+8 连续分窗，页面显示本地时间。原有间隔模式按实际经过的小时数执行。
                  </HelpTip>
                </div>
                <small v-if="config.inspectionMode !== 'interval'">值班时段内随机巡检 · 每号每窗最多 1 次</small>
              </div>
              <BudgetMeter v-model="config.dailyLimit" :budget="saved.budget" :estimated="estimated" :automatic="config.automatic" :windowed="config.inspectionMode !== 'interval'" />
              <QuestionBank v-model="config.methods" :questions="saved.questions" />
              <div v-if="report && config.key && config.model" class="note">
                <span v-if="report.access?.target && report.access.target !== config.model">全局映射至 {{ report.access.target }} · </span>
                {{ report.authorized ? `Key 已授权 ${report.authorized.length} / ${report.ids.length} 个账号` : '暂时无法核验权限' }}<template v-if="report.access?.target">
                  <span v-if="report.access.restricted.length"> · 模型受限 {{ report.access.restricted.length }}</span>
                  <span v-if="report.ids.length > report.access.allowed.length + report.access.restricted.length"> · 账号无权限 {{ report.ids.length - report.access.allowed.length - report.access.restricted.length }}</span>
                </template>
              </div>
            </template>
            <InspectionForecast v-if="report?.forecast && config.inspectionMode !== 'interval' && !invalid" :plan="report.forecast" :automatic="config.automatic" :names="names" :dirty="dirty || simulation" :pending="pending" @page="forecastPage = $event" />
          </section>
        </fieldset>
        <p v-else-if="busy">
          正在读取账号目录…
        </p>
        <Comparison v-if="saved && tab === 'check'" :saved="saved" :names="names" :dirty="dirty || busy || pending || simulation || checking" :authorized="report?.authorized ?? null" @busy="checking = $event" @changed="catalogRevision++" @complete="!dirty && !simulation && !checking && load()" />
        <History v-if="saved && tab === 'check'" :saved="saved" :names="names" :dirty="dirty || busy || pending || simulation || checking" :authorized="report?.authorized ?? null" :restricted="report?.access?.restricted ?? []" @busy="checking = $event" @changed="load()" />
      </template>
    </main>
  </ZConfigProvider>
</template>

<style scoped>
.condition {
  flex: 1;
  overflow-wrap: anywhere;
  min-width: 140px;
}
</style>
