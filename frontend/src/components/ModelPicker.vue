<script setup lang="ts">
import { ref, watch } from 'vue'
import { manager } from '@/api/modules/manager'
import HelpTip from './HelpTip.vue'

const props = defineProps<{ clientKey: string }>()
const emit = defineEmits<{ refresh: [] }>()
const model = defineModel<string>({ required: true })
const list = ref<string[]>([])
const loading = ref(false)
const error = ref('')
let request = 0
async function load() {
  const seq = ++request
  list.value = []
  error.value = ''
  loading.value = !!props.clientKey
  if (!props.clientKey)
    return
  try {
    const models = await manager.models(props.clientKey)
    if (seq === request)
      list.value = models
  }
  catch (e) {
    if (seq === request)
      error.value = String(e)
  }
  finally {
    if (seq === request)
      loading.value = false
  }
}
watch(() => props.clientKey, load, { immediate: true })
</script>

<template>
  <div class="picker">
    <label for="cm-model">
      请求模型
      <select id="cm-model" v-model="model" :disabled="!clientKey || loading || !list.length">
        <option value="">{{ !clientKey ? '请先选择 Key' : loading ? '加载中…' : list.length ? '请选择模型' : '暂无可用模型' }}</option>
        <option v-if="model && !list.includes(model)" :value="model" disabled>{{ model }}{{ loading ? '' : ' · 待核实' }}</option>
        <option v-for="id in list" :key="id" :value="id">{{ id }}</option>
      </select>
    </label>
    <HelpTip label="请求模型">
      由 CPR 提供所选 Key 的可见模型。按全局映射预检账号权限，插件别名及动态路由以宿主执行结果为准。
    </HelpTip>
    <button v-if="clientKey" type="button" :disabled="loading" @click="load(); emit('refresh')">
      刷新目录
    </button>
    <small v-if="error" role="alert">目录不可用，请检查 CPR 的账号模型缓存后重试</small>
    <small v-else-if="clientKey && !loading && model && !list.includes(model)" role="alert">当前模型不可见，请重选</small>
  </div>
</template>

<style scoped>
.picker {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  max-width: 100%;
}
label {
  flex-wrap: nowrap;
}
select {
  width: min(188px, 42vw);
}
@media (max-width: 460px) {
  select {
    width: min(155px, 36vw);
  }
}
button {
  font-size: 12px;
}
</style>
