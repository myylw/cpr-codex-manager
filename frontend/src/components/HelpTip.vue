<script setup lang="ts">
import { ZPopover } from '@codex-proxy/ui'
import { CircleHelp } from '@lucide/vue'

defineProps<{ label: string }>()
</script>

<template>
  <ZPopover trigger="hover-click" role="tooltip" placement="bottom-start" :show-after="180" class="help">
    <template #reference="{ id, open }">
      <button type="button" :aria-label="`${label}说明`" :aria-describedby="open ? id : undefined">
        <CircleHelp :size="15" />
      </button>
    </template>
    <div class="tip">
      <slot />
    </div>
  </ZPopover>
</template>

<style scoped>
.help {
  vertical-align: middle;
  margin-left: 4px;
}
.help button {
  display: inline-flex;
  padding: 3px;
  cursor: help;
  color: var(--muted);
  border: none;
  background: transparent;
}
.help button:hover,
.help button:focus-visible {
  color: var(--brand);
}
.tip {
  width: min(310px, 85vw);
  padding: 12px 14px;
  font-size: 13px;
  line-height: 1.7;
}
</style>
