<script setup lang="ts">
import type { Snapshot } from './duty'
import { ZPopover } from '@codex-proxy/ui'
import { computed } from 'vue'
import { time } from '@/api/modules/manager'

const props = defineProps<{ snapshot: Snapshot, account: string, name: string }>()
const row = computed(() => props.snapshot.states.get(props.account))
const keys = ['short', 'week'] as const
function date(value: string) {
  const d = new Date(value)
  return Number.isFinite(+d) ? `${d.getMonth() + 1}/${d.getDate()} ${time(+d)}` : '未知'
}
</script>

<template>
  <ZPopover v-if="row" trigger="hover-click" role="tooltip" placement="bottom-start" :show-after="140" :enterable="false">
    <template #reference="{ id, open }">
      <button type="button" class="status" :class="row.rest ? 'off' : row.reason ? 'limited' : 'ready'" :aria-label="`${name} · ${row.label}`" :aria-describedby="open ? id : undefined">
        {{ row.label }}
      </button>
    </template>
    <div class="duty-tip">
      <b>{{ name }}</b>
      <span>{{ row.rest ? `轮休至 ${time(row.rest[1])}` : '当前值班' }} · {{ row.reason || '宿主状态正常' }}</span>
      <template v-if="row.state">
        <span v-if="row.state.rateLimitedUntil">限流复查时间 {{ date(row.state.rateLimitedUntil) }}</span>
        <span v-if="row.state.capacity?.totalSlots != null">并发 {{ row.state.capacity.usedSlots ?? '—' }} / {{ row.state.capacity.totalSlots }}</span>
        <span v-for="k in keys" :key="k">
          {{ k === 'short' ? '5 小时' : '周' }}额度
          <template v-if="row.state[k]?.used != null">
            已用 {{ Number(row.state[k].used.toFixed(1)) }}%{{ row.state[k].stale ? '（快照已过期）' : '' }}
          </template>
          <template v-else>暂无用量</template>
          <template v-if="row.state[k]?.limit != null"> · 上限 {{ row.state[k].limit }}%</template>
          <template v-if="row.state[k]?.resetAt"> · {{ date(row.state[k].resetAt) }} 重置</template>
        </span>
      </template>
    </div>
  </ZPopover>
</template>

<style scoped>
.status {
  display: block;
  font-size: 12px;
  padding: 1px 6px;
  border: none;
  border-radius: 5px;
  background: color-mix(in srgb, currentColor 9%, var(--panel));
}
.ready {
  color: color-mix(in srgb, var(--on) 69%, var(--fg));
}
.limited {
  color: var(--z-color-warning-on-container, #885114);
}
.off {
  color: var(--brand);
}
:global([data-z-overlay]:has(> .duty-tip)) {
  pointer-events: none;
}
.duty-tip {
  display: grid;
  gap: 5px;
  font-size: 13px;
  max-width: min(340px, 80vw);
  overflow-wrap: anywhere;
  padding: 12px 14px;
}
</style>
