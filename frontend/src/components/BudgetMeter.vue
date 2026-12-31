<script setup lang="ts">
import type { Overview } from '@/api/modules/manager'
import { computed } from 'vue'
import { time } from '@/api/modules/manager'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ budget: Overview['budget'], estimated: number | null, windowed: boolean, automatic: boolean }>()
const limit = defineModel<number | null>({ required: true })
const left = computed(() => limit.value ? Math.max(0, limit.value - props.budget.used) : 0)
function toggle() {
  limit.value = limit.value === null ? Math.max(props.estimated ?? 0, 24, props.budget.used) : null
}
</script>

<template>
  <div class="budget">
    <div class="line">
      <div class="actions">
        <b>每日巡检预算<HelpTip label="每日巡检预算">每个插件实例单独计数，所有手动与自动巡检共用。按 UTC+8 零点重置，关闭限制不清零。每道轻量题预留 1 次，完整指纹预留 3 次。请求失败或中断不退还，实际用量以 CPR 为准。</HelpTip></b>
        <label for="cm-cap"><input id="cm-cap" type="checkbox" :checked="limit !== null" @change="toggle">{{ limit === null ? '限制请求数' : '每日最多' }}</label>
        <label v-if="limit !== null" for="cm-limit"><input id="cm-limit" v-model.number="limit" aria-label="每日请求上限" type="number" min="1" max="36000"> 次</label>
      </div>
      <small v-if="estimated !== null && windowed">{{ automatic ? '明日按窗口预计' : '若开启，明日按窗口预计' }} {{ estimated }} 次{{ limit && limit < estimated ? ` · 预算最多 ${limit} 次` : '' }}<HelpTip label="窗口用量估算">按 UTC+8 下一个自然日的授权账号和值班交集试算，跨日窗口只在预测执行点所在日期计一次。未扣除每日预算、手动检测和 CPR 临时限制。</HelpTip></small>
      <small v-else-if="estimated !== null">按值班时长估算，自动巡检约 {{ estimated }} 次 / 天</small>
    </div>
    <div class="line">
      <span>今日已预留 <b>{{ budget.used }}</b> 次 <template v-if="limit">· 剩余 <b>{{ left }}</b> 次</template><template v-else>· 无上限</template></span>
      <div v-if="limit" class="meter">
        <i :style="{ width: `${Math.min(100, budget.used / limit * 100)}%` }" />
      </div>
      <small>本地时间 {{ time(budget.resetAt) }} 重置</small>
    </div>
  </div>
</template>

<style scoped>
.budget {
  display: grid;
  gap: 10px;
  padding: 14px 0;
  border-block: 1px solid var(--edge);
}
.meter {
  flex: 1;
  min-width: 75px;
  background: var(--off);
  border-radius: 6px;
  overflow: hidden;
}
.meter i {
  display: block;
  height: 6px;
  background: var(--brand);
}
</style>
