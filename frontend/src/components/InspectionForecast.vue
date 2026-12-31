<script setup lang="ts">
import type { Forecast, ForecastCell, WindowRange } from '@/api/modules/manager'
import { computed, ref, watch } from 'vue'
import HelpTip from './HelpTip.vue'
import { moment, topic, useWindowColumns, windowRange } from './useWindowColumns'

const props = defineProps<{ plan: Forecast, names: Record<string, string>, automatic: boolean, dirty: boolean, pending: boolean }>()
const emit = defineEmits<{ page: [value: number] }>()
const open = ref(false)
const offset = ref(0)
const width = useWindowColumns()
const current = computed(() => props.plan.columns[0]!)
const columns = computed(() => props.plan.columns.slice(offset.value, offset.value + width.value))
const rows = computed(() => props.plan.rows.map(row => ({
  ...row,
  slots: columns.value.map((w, i) => ({ w, cell: row.cells[i + offset.value]!, rests: row.breaks.filter(([a, b]) => b > w.start && a < w.end) })),
})))
const pages = computed(() => Math.ceil(props.plan.total / 10))
watch([width, () => current.value.start], () => {
  offset.value = 0
})
function position(w: WindowRange, t: number) {
  return `${Math.max(0, Math.min(100, (t - w.start) / (w.end - w.start) * 100))}%`
}
function describe(cell: ForecastCell, start: number) {
  if (cell.state === 'rest')
    return '休息'
  if (cell.state === 'cooldown')
    return '冷却中'
  if (cell.state === 'due')
    return '待维护'
  return `${cell.state === 'used' ? '已占用 ' : ''}${moment(cell.at!, start)}`
}
</script>

<template>
  <div class="forecast" :aria-busy="pending">
    <div class="line">
      <div class="controls">
        <b>巡检计划<HelpTip label="巡检计划">按本地时间显示当前及后续 5 个窗口。只计算授权账号，圆点为预计巡检时间。启用自动巡检或修改周期后会从保存时算起。遇到宿主休班、限流或预算不足，只在本窗口内等待。已占用表示本窗口的自动名额已使用。下轮同题会标记为横评。</HelpTip></b>
        <small>{{ !automatic ? '自动巡检关闭 · 仅试算' : dirty ? '未保存 · 试算' : '当前窗口' }} · {{ windowRange(current) }} · {{ current.method ? topic(current.method) : '按账号轮换' }}</small>
      </div>
      <button type="button" :aria-expanded="open" @click="open = !open">
        {{ open ? '收起计划' : '预览 6 个窗口' }}
      </button>
    </div>
    <template v-if="open">
      <div class="line">
        <div class="legend">
          <span><i class="active" />值班</span><span><i class="rest" />休息</span><span><i class="point" />巡检时间</span>
        </div>
        <div v-if="width < plan.columns.length" class="actions">
          <button :disabled="!offset" @click="offset = Math.max(0, offset - width)">
            前一组
          </button>
          <small>{{ offset + 1 }}–{{ offset + columns.length }} / {{ plan.columns.length }}</small>
          <button :disabled="offset + width >= plan.columns.length" @click="offset += width">
            后一组
          </button>
        </div>
      </div>
      <div class="schedule" :style="{ gridTemplateColumns: `minmax(68px, 15%) repeat(${columns.length}, minmax(0, 1fr))` }">
        <small class="name">账号</small>
        <div v-for="w in columns" :key="w.start" class="heading" :class="{ now: w.start === current.start }">
          <b>{{ w.method ? topic(w.method) : '独立轮换' }}</b>
          <small>{{ windowRange(w) }}</small>
        </div>
        <template v-for="row in rows" :key="row.id">
          <span class="name" :title="row.id">{{ names[row.id] || row.id }}</span>
          <div v-for="{ w, cell, rests } in row.slots" :key="w.start" class="slot">
            <span v-if="cell.method && (!w.method || w.method !== cell.method || cell.replacement)" class="topic">{{ cell.replacement ? '横评 · ' : '' }}{{ topic(cell.method) }}</span>
            <span :class="{ muted: cell.state !== 'planned' }">{{ describe(cell, w.start) }}</span>
            <div class="period" aria-hidden="true">
              <i v-for="[a, b] in rests" :key="a" class="rest" :style="{ left: position(w, a), right: `calc(100% - ${position(w, b)})` }" />
              <i v-if="cell.at !== null" class="point" :style="{ left: position(w, cell.at) }" />
            </div>
          </div>
        </template>
      </div>
      <div v-if="pages > 1" class="pager">
        <button :disabled="pending || !plan.page" @click="emit('page', plan.page - 1)">
          上一页
        </button>
        {{ plan.page + 1 }} / {{ pages }}
        <button :disabled="pending || plan.page + 1 >= pages" @click="emit('page', plan.page + 1)">
          下一页
        </button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.forecast {
  border-top: 1px solid var(--edge);
  padding-top: 14px;
  display: grid;
  gap: 14px;
  min-width: 0;
}
.forecast > .line > button {
  margin-inline-start: auto;
}
.schedule {
  display: grid;
  align-items: center;
  gap: 12px;
  font-size: 13px;
  text-align: center;
}
.schedule .name {
  text-align: left;
}
.heading,
.slot {
  min-width: 0;
  overflow-wrap: anywhere;
}
.heading small,
.topic {
  display: block;
  font-size: 12px;
}
.now,
.topic {
  color: var(--brand);
}
.period {
  position: relative;
  height: 6px;
  margin: 6px 4px 2px;
  border-radius: 2px;
  background: var(--on);
}
.period i {
  position: absolute;
  inset-block: 0;
}
.period .point,
.legend .point {
  --cell: var(--brand);
  background: var(--brand);
  height: 10px;
  width: 10px;
  border-radius: 50%;
}
.period .point {
  transform: translate(-50%, -2px);
  box-shadow: 0 0 0 1.5px var(--panel);
}
</style>
