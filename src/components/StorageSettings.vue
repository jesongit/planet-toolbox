<script setup lang="ts">
import { watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { formatBytes, storageRows, useStorage } from '../storage'

const props = defineProps<{ visible: boolean; installing: boolean }>()
const { usage, busy, message, error, load } = useStorage(invoke, () => props.installing)
watch(() => props.visible, visible => { if (visible) void load() }, { immediate: true })
</script>

<template>
  <div class="group storage">
    <dl v-if="usage">
      <div v-for="[key, label] in storageRows" :key="key">
        <dt>{{ label }}</dt><dd>{{ formatBytes(usage[key]) }}</dd>
      </div>
    </dl>
    <div class="actions">
      <button class="refresh" :disabled="busy" @click="load()">刷新统计</button>
      <button class="refresh" :disabled="busy || installing" @click="load(true)">清理网页缓存</button>
    </div>
    <small v-if="busy || message" role="status">{{ busy ? '处理中…' : message }}</small>
    <small v-if="usage?.partial">部分目录未统计，结果可能不完整</small>
    <small v-if="usage?.backups">启动时手账和设置正常，会自动清理可核验的历史升级备份。待恢复或无法核验的备份会保留。</small>
    <small v-if="usage?.screenshots">截图不会自动清理，可在「图片 → 星笺工具箱」中管理。</small>
    <small v-if="error" role="alert">{{ error }}</small>
  </div>
</template>

<style scoped>
.storage { padding-block: 9px; font-size: 13px; overflow-wrap: anywhere; }
dl { margin: 0 0 6px; }
dl div, .actions { display: flex; justify-content: space-between; flex-wrap: wrap; align-items: center; gap: 4px; }
dl div { min-height: 28px; }
dd { margin: 0; font-variant-numeric: tabular-nums; }
small { display: block; color: var(--ink-2); font-size: 12px; line-height: 1.6; }
.actions { margin: 6px 0; }
[role=alert] { color: var(--coral-ink); }
</style>
