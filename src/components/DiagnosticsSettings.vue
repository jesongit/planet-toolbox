<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useDiagnostics } from '../diagnostics'

const props = defineProps<{ native: boolean; visible: boolean }>()
const { status, ready, saving, opening, readError, actionError, setActive, toggle, open } = useDiagnostics(invoke)
const disabled = computed(() => !ready.value || saving.value || opening.value)
const shown = ref(!document.hidden)
function onVisibilityChange() { shown.value = !document.hidden }
document.addEventListener('visibilitychange', onVisibilityChange)
watch(() => props.native && props.visible && shown.value, setActive, { immediate: true })
onUnmounted(() => {
  document.removeEventListener('visibilitychange', onVisibilityChange)
  setActive(false)
})
</script>

<template>
  <div class="group diagnostics">
    <div class="row">
      <span>Debug</span>
      <button role="switch" aria-label="Debug 调试日志" :disabled="disabled" :aria-checked="status.enabled" @click="toggle" />
      <button class="refresh" :disabled="disabled" @click="open">打开日志目录</button>
    </div>
    <small v-if="ready && status.enabled && !readError && (status.cpu != null || status.memory != null)" class="metrics">
      主进程
      <span>CPU {{ status.cpu == null ? '—' : `${status.cpu.toFixed(1)}%` }}</span>
      <span>内存 {{ status.memory == null ? '—' : `${status.memory.toFixed(1)} MiB` }}</span>
    </small>
    <small v-if="readError" class="warning" role="alert">{{ readError }}</small>
    <small v-if="actionError || status.error" class="warning" role="alert">{{ actionError || status.error }}</small>
  </div>
</template>

<style scoped>
.diagnostics { font-size: 14px; overflow-wrap: anywhere; }
.row, .metrics { display: flex; align-items: center; gap: 8px; }
.row { min-height: 44px; }
.refresh { margin-left: auto; }
small { display: block; font-size: 12px; margin-bottom: 8px; color: var(--ink-2); }
.metrics { flex-wrap: wrap; font-variant-numeric: tabular-nums; }
.warning { color: var(--coral-ink); }
</style>
