<script setup lang="ts">
import type { Method, Overview } from '@/api/modules/manager'
import { computed, ref } from 'vue'
import { labels } from '@/api/modules/manager'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ questions: Overview['questions'] }>()
const methods = defineModel<Method[]>({ required: true })
const preview = ref<Method>('candy')
const selected = computed(() => props.questions.find(q => q.method === preview.value))
const open = ref(false)
</script>

<template>
  <div class="line">
    <b>自动轮换题目<HelpTip label="自动轮换题目">每次巡检只发一道轻量题，按勾选顺序循环。全局同步按时间窗口换题，独立轮换按每个账号的进度换题。手动检测和临时横评不推进独立轮换。叮咚鸡是接梗测试，单次未命中不能判断模型能力。</HelpTip> <small>已选 {{ methods.length }} / {{ questions.length }}</small></b>
    <button type="button" :aria-expanded="open" @click="open = !open">
      {{ open ? '收起题面' : '查看题面' }}
    </button>
  </div>
  <div class="choices">
    <label v-for="q in questions" :key="q.method" :for="`cm-method-${q.method}`">
      <input :id="`cm-method-${q.method}`" v-model="methods" type="checkbox" :value="q.method">{{ labels[q.method] }}
      <span v-if="methods.length > 1 && methods.includes(q.method)" class="order" :aria-label="`轮换顺序第 ${methods.indexOf(q.method) + 1} 题`">{{ methods.indexOf(q.method) + 1 }}</span>
    </label>
  </div>
  <div v-if="open && selected" class="question">
    <div class="line">
      <label for="cm-question">预览题目<select id="cm-question" v-model="preview"><option v-for="q in questions" :key="q.method" :value="q.method">{{ labels[q.method] }}</option></select></label>
      <small>{{ selected.version }} · {{ preview === 'ding' ? '回答包含' : '整数等于' }}「{{ selected.expected }}」· 答案仅在本地判分</small>
    </div>
    <small>{{ selected.context }}</small>
    <p>{{ selected.prompt }}</p>
  </div>
</template>

<style scoped>
.order {
  background: var(--tint);
  color: var(--brand);
  border-radius: 50%;
  font-size: 12px;
  text-align: center;
  width: 18px;
  line-height: 18px;
  font-weight: 600;
}
.question {
  display: grid;
  gap: 10px;
  padding: 14px;
  border-radius: 9px;
  background: var(--tint);
  min-width: 0;
}
.question p {
  white-space: pre-wrap;
  font-family: ui-monospace, monospace;
  overflow-wrap: anywhere;
}
button {
  font-size: 13px;
}
</style>
