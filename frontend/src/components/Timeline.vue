<script setup lang="ts">
import type { Config, Overview, Preview } from '@/api/modules/manager'
import { computed, ref, watch } from 'vue'
import { duration, hour, seats, time, total } from '@/api/modules/manager'

import { dutySnapshot } from './duty'
import DutyBadge from './DutyBadge.vue'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ p: Preview, names: Record<string, string>, target: number, simulated: boolean, active: boolean, backfill: Config['backfill'], saved: Overview, draft: boolean }>()
const snapshot = computed(() => props.saved.revision && !props.simulated && !props.draft ? dutySnapshot(props.saved) : null)
const ids = computed(() => Object.keys(props.p.ranges))
const next = computed(() => Object.values(props.p.ranges).flat(2).filter(t => t > props.p.at && t < props.p.at + 24 * hour).sort((a, b) => a - b)[0])
const page = ref(0)
watch(ids, () => {
  if (page.value * 12 >= ids.value.length)
    page.value = 0
})
function position(ms: number) {
  return `${ms / (24 * hour) * 100}%`
}
function span(id: string) {
  return props.p.ranges[id]!.map(([a, b]) => `休息 ${time(a)} – ${time(b)}`).join('、') || '全天值班'
}
</script>

<template>
  <div class="line">
    <h2>
      未来 24 小时<HelpTip label="未来 24 小时">
        按本地时间展示排班。休息时暂停接新会话，已有绑定可以继续。{{ backfill === 'strict' ? '当班账号不可用时也不提前补位。' : '当班账号不可用时允许提前补位。' }}名单变化当天休息可能缩短。额度耗尽不计入休息，不改变排班。
      </HelpTip><small v-if="simulated || !active">{{ simulated ? '模拟名单' : '轮休关闭 · 仅预览' }}</small>
    </h2>
    <div class="legend">
      <span><i class="active" />值班</span><span><i class="rest" />休息</span>
    </div>
  </div>
  <div class="metrics">
    <div><small>参与账号</small><strong>{{ ids.length }}</strong></div>
    <div><small>计划同时值班</small><strong>{{ seats(p) }}</strong></div>
    <div><small>每号每日预计休息</small><strong>{{ duration(p.duration) }}</strong></div>
    <div><small>下次交接</small><strong>{{ next ? time(next) : '—' }}</strong></div>
  </div>
  <div v-if="snapshot && ids.length" class="controls live">
    <b>当前状态 · {{ time(snapshot.at) }}<HelpTip label="当前状态">根据已保存的排班与 CPR 快照估算，不预判临时补位、具体模型权限和请求排队。额度受限只统计值班账号。点击或悬停账号状态可查看详情。</HelpTip></b>
    <span>值班 {{ snapshot.duty }}</span>
    <span>预计可用 <b>{{ snapshot.unknown ? '—' : snapshot.ready.size }}</b></span>
    <span>轮休 {{ snapshot.resting }}</span>
    <span>额度受限 {{ snapshot.unknown ? '—' : snapshot.quota }}</span>
    <span v-if="snapshot.unknown">状态未知 {{ snapshot.unknown }}</span>
  </div>
  <p v-if="!ids.length" class="hint">
    没有符合条件的账号。可以添加模拟账号试算，空名单不会扩大范围。
  </p>
  <p v-else-if="p.minimum > ids.length" class="hint">
    比最低值班人数少 {{ p.minimum - ids.length }} 个账号，当前全部值班。
  </p>
  <p v-else-if="ids.length === 1" class="hint">
    只有一个账号，没有替补，保留全天值班。
  </p>
  <p v-else-if="p.duration < target * hour" class="hint">
    至少 {{ p.minimum }} 个值班时，每号最多休息 {{ duration(p.duration) }}。原目标 {{ target }} 小时会保留，降低下限或增加账号可延长休息。
  </p>
  <div v-if="ids.length" class="timeline">
    <div class="track ticks">
      <span>本地时间</span><div class="scale">
        <span v-for="i in [0, 6, 12, 18, 24]" :key="i">{{ time(p.at + i * hour) }}</span>
      </div><span>累计休息</span>
    </div>
    <div v-for="id in ids.slice(page * 12, page * 12 + 12)" :key="id" class="track">
      <div class="member">
        <span class="name" :title="id">{{ names[id] || id }}</span>
        <DutyBadge v-if="snapshot" :snapshot="snapshot" :account="id" :name="names[id] || id" />
      </div>
      <div class="bar" :title="span(id)" role="img" :aria-label="`休息时段 ${span(id)}`">
        <i v-for="[a, b] in p.ranges[id]" :key="a" class="rest" :style="{ left: position(a - p.at), width: position(b - a) }" />
      </div>
      <span>{{ duration(total(p.ranges[id]!)) }}</span>
    </div>
  </div>
  <div v-if="ids.length > 12" class="pager">
    <button :disabled="page === 0" @click="page--">
      上一页
    </button>{{ page + 1 }} / {{ Math.ceil(ids.length / 12) }}<button :disabled="(page + 1) * 12 >= ids.length" @click="page++">
      下一页
    </button>
  </div>
</template>

<style scoped>
.live {
  border-radius: 8px;
  background: var(--tint);
  font-size: 13px;
  padding: 10px 12px;
  row-gap: 6px;
}
.member {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  min-width: 0;
  gap: 3px 8px;
}
</style>
