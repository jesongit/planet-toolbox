<script setup lang="ts">
import { onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useDiagnostics } from '../diagnostics'

const props = defineProps<{ native: boolean; visible: boolean }>()
const { status, ready, saving, opening, readError, actionError, folderMessage, folderFailed, setActive, toggle, open,
  diagnosing, environment, environmentError, diagnose } = useDiagnostics(invoke)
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
    <div class="row logs">
      <button class="soft" :disabled="diagnosing" @click="diagnose">{{ diagnosing ? '诊断中…' : '环境诊断' }}</button>
      <button class="soft" :disabled="opening" @click="open">{{ opening ? '正在打开…' : '打开日志目录' }}</button>
    </div>
    <small class="files">运行日志 runtime-*.jsonl · 最多 2 份</small>
    <small>默认仅在本机记录运行概况和故障，不自动上传</small>
    <small v-if="folderMessage" :class="{warning:folderFailed}" :role="folderFailed ? 'alert' : 'status'">{{ folderMessage }}</small>
    <small v-if="environmentError" class="warning" role="alert">{{ environmentError }}</small>
    <div v-if="environment" class="environment" role="status">
      <strong :class="{warning:environment.failed}">{{ environment.title }}<template v-if="environment.code"> · {{ environment.code }}</template></strong>
      <small v-if="environment.evidence">{{ environment.evidence }}</small>
      <p v-if="environment.detail">{{ environment.detail }}</p>
      <dl>
        <div v-for="[label, value] in environment.rows" :key="label">
          <dt>{{ label }}</dt><dd>{{ value }}</dd>
        </div>
      </dl>
    </div>
    <div class="row debug">
      <span>Debug 调试日志</span>
      <button role="switch" aria-label="Debug 调试日志" :disabled="!ready || saving" :aria-checked="status.enabled" @click="toggle" />
    </div>
    <small v-if="ready && status.enabled && !readError && (status.cpu != null || status.memory != null)" class="metrics">
      主进程
      <span>CPU {{ status.cpu == null ? '—' : `${status.cpu.toFixed(1)}%` }}</span>
      <span>内存 {{ status.memory == null ? '—' : `${status.memory.toFixed(1)} MiB` }}</span>
    </small>
    <small v-if="readError" class="warning" role="alert">{{ readError }}</small>
    <small v-if="actionError" class="warning" role="alert">{{ actionError }}</small>
    <small v-if="status.error" class="warning" role="alert">{{ status.error }}</small>
  </div>
</template>

<style scoped>
.diagnostics { font-size: 14px; overflow-wrap: anywhere; }
.row, .metrics { display: flex; align-items: center; gap: 8px; }
.row { min-height: 44px; justify-content: space-between; }
.logs { padding: 8px 0 5px; flex-wrap: wrap; }
.logs button { flex: 1; background: var(--blue-soft); color: var(--blue-ink); }
.debug, .environment { border-top: 1px solid var(--line-soft); }
.environment { padding: 8px 0; font-size: 13px; }
.environment small, .files { margin-bottom: 0; }
.environment p { margin-top: 4px; line-height: 1.6; }
dl { margin: 5px 0 0; font-size: 12px; font-variant-numeric: tabular-nums; }
dl div { display: flex; justify-content: space-between; gap: 0 6px; flex-wrap: wrap; }
dt { color: var(--ink-2); }
dd { margin-left: auto; }
small { display: block; font-size: 12px; margin-bottom: 8px; color: var(--ink-2); }
.metrics { flex-wrap: wrap; font-variant-numeric: tabular-nums; }
.warning { color: var(--coral-ink); }
</style>
