<script setup lang="ts">
import type { Cell } from './historyTimeline'
import type { Gap } from '@/api/modules/manager'
import { ZPopover } from '@codex-proxy/ui'
import { hour, outcomes } from '@/api/modules/manager'
import { gapLabels, shade } from './historyTimeline'
import { moment, topic, windowRange } from './useWindowColumns'

const props = defineProps<{ cells: Cell[], name: string, selected?: number, now: number, ticks: boolean }>()
defineEmits<{ select: [cell: Cell] }>()
function summary(c: Cell) {
  if (c.judged === 0)
    return c.samples.length ? `${c.samples.length} 次检测 · 暂无判定` : c.gaps.length ? '' : '无记录'
  return `符合率 ${Math.round(100 * c.passed / c.judged)}% · ${c.passed}/${c.judged} 次`
}
function reason([, end, cause]: Gap) {
  const name = gapLabels[cause]
  if (cause === 'rest')
    return name
  if (end > props.now)
    return cause === 'missed' ? '本轮待测' : `本轮待测 · ${name}`
  if (cause === 'missed')
    return '缺测'
  return `未测 · 本轮曾遇到${name}`
}
function cover(c: Cell, [a, b, kind]: Gap) {
  const left = Math.max(c.start, a)
  const right = Math.min(c.end, b)
  const width = c.end - c.start
  // 手动检测仍是有效样本，未执行的自动轮次只在底部标记。
  return {
    left: `${(left - c.start) / width * 100}%`,
    width: `${(right - left) / width * 100}%`,
    top: c.samples.some(e => left <= e.at && e.at < right) ? '78%' : '0',
    background: kind === 'rest' ? 'var(--off)' : b > props.now ? 'var(--tint)' : 'var(--missing)',
  }
}
function marker(c: Cell) {
  if (c.judged)
    return c.issue ? '!' : c.passed === 0 ? '×' : ''
  if (c.peak)
    return ({ error: '!', unknown: '?', running: '…', skipped: '–', pass: '', miss: '×' })[c.peak.status]
  if (c.gaps.some(g => g[2] === 'quota'))
    return '额'
  return c.gaps.some(g => g[1] > props.now && g[2] !== 'rest') ? '…' : ''
}
function timing(c: Cell) {
  return c.samples.map(s => `${moment(s.at, c.start)} ${topic(s.method)} · ${outcomes[s.status]} · ${s.elapsed} ms`)
}
</script>

<template>
  <div class="ribbon">
    <ZPopover
      v-for="c in cells" :key="c.start" class="piece" role="tooltip" placement="top"
      :trigger="c.peak ? 'hover' : 'hover-click'" :show-after="120" :hide-after="0" :enterable="false"
      :style="{ flexGrow: (c.end - c.start) / hour }"
    >
      <template #reference="{ id, open }">
        <button
          type="button" class="cell slot" :class="[c.peak?.status || 'empty', { plain: !c.peak }]"
          :style="{ '--cell': shade(c) }" :aria-pressed="c.peak && c.samples.some(s => s.at === selected)"
          :aria-label="[name, windowRange(c), summary(c), ...c.gaps.map(reason), ...timing(c)].filter(Boolean).join(' · ')"
          :aria-describedby="open ? id : undefined" @click="c.peak && $emit('select', c)"
        >
          <i v-for="g in c.gaps" :key="g[0]" class="cover" :style="cover(c, g)" />
          <template v-if="ticks">
            <i v-for="s in c.samples" :key="s.at" class="actual" :style="{ left: `${Math.min(98, (s.at - c.start) / (c.end - c.start) * 100)}%` }" />
          </template>
          <span>{{ marker(c) }}</span>
        </button>
      </template>
      <div class="cm-inspection-peek">
        <b>{{ name }} · {{ windowRange(c) }}</b>
        <span v-if="summary(c)">{{ summary(c) }}</span>
        <span v-for="text in timing(c).slice(-4)" :key="text">{{ text }}</span>
        <span v-if="c.samples.length > 4">另有 {{ c.samples.length - 4 }} 次 · 点击查看全部</span>
        <span v-for="g in c.gaps.slice(0, 4)" :key="g[0]"><template v-if="g[0] !== c.start || g[1] !== c.end">{{ windowRange({ start: g[0], end: g[1] }) }} · </template>{{ reason(g) }}</span>
        <span v-if="c.gaps.length > 4">另有 {{ c.gaps.length - 4 }} 轮未测</span>
      </div>
    </ZPopover>
  </div>
</template>

<style scoped>
.ribbon {
  display: flex;
  gap: 1px;
  min-width: 0;
}
.piece {
  min-width: 2px;
  flex-basis: 0;
}
.slot {
  width: 100%;
  height: 25px;
  position: relative;
  overflow: hidden;
  font-weight: 650;
}
.slot.plain {
  color: var(--fg);
  cursor: help;
}
.slot span {
  position: relative;
}
.slot[aria-pressed='true'] {
  outline: 2px solid var(--fg);
}
.slot i {
  position: absolute;
  bottom: 0;
  pointer-events: none;
}
.actual {
  width: 2px;
  height: 6px;
  background: var(--panel);
  transform: translateX(-50%);
}
/* 浮层挂在 body 上。鼠标跨行查看记录时必须能直接命中提示下方的色块。 */
:global([data-z-overlay]:has(> .cm-inspection-peek)) {
  pointer-events: none;
}
.cm-inspection-peek {
  display: grid;
  gap: 5px;
  padding: 12px;
  font-size: 13px;
  max-width: min(350px, 85vw);
  overflow-wrap: anywhere;
}
@media (max-width: 720px) {
  .slot {
    height: 30px;
  }
}
</style>
