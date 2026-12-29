<script setup lang="ts">
import { computed, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { formatBytes, storageRows, useStorage } from '../storage'
import type { ResetRequest } from '../journal-actions'

const props = defineProps<{ journalUid: string; visible: boolean; installing: boolean; blocked: boolean; previewReset: () => ResetRequest }>()
const { usage, busy, message, error, load } = useStorage(invoke, () => props.installing)
watch(() => props.visible, visible => { if (visible) void load() }, { immediate: true })
const dialog = ref<HTMLDialogElement>()
const request = shallowRef<ResetRequest>()
const all = ref(false), saving = ref(false)
const disabled = computed(() => busy.value || props.blocked || props.installing || saving.value || !props.visible)
function preview() {
  if (disabled.value || !dialog.value || dialog.value.open) return
  all.value = false
  request.value = props.previewReset()
  dialog.value.showModal()
}
function cancel() {
  if (saving.value) return
  request.value?.cancel()
  request.value = undefined
  dialog.value?.close()
}
watch(() => props.visible, visible => { if (!visible) cancel() })
watch(() => props.journalUid, () => { cancel(); message.value = error.value = '' })
async function confirm() {
  if (disabled.value || !dialog.value?.open || !request.value) return
  saving.value = true
  const uid = props.journalUid
  error.value = message.value = ''
  try {
    await request.value.confirm(all.value)
    await load()
    if (uid !== props.journalUid) return
    message.value = all.value ? '已重置当前手账，其他账号和工具设置已保留。' : '已重置当前账号的图鉴和今日生物统计。'
  } catch (e) {
    error.value = e instanceof Error ? e.message : '重置未完成，请核对本机记录。'
  } finally {
    request.value = undefined
    dialog.value?.close()
    saving.value = false
  }
}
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
      <button class="danger" :disabled="disabled" aria-haspopup="dialog" @click="preview">重置数据</button>
    </div>
    <dialog ref="dialog" aria-labelledby="reset-title" @cancel.prevent="cancel">
      <strong id="reset-title">重置手账 · UID {{ journalUid }}</strong>
      <p>将清除全部 {{ request?.count ?? 0 }} 项图鉴标记（含焕彩、烹饪熟练度和成就）及今日生物统计。</p>
      <label><input type="checkbox" v-model="all" :disabled="saving" />同时重置当前账号的其他记录</label>
      <p v-if="all" class="extra">清空固定和最近查看，恢复默认每日任务并删除自定义任务和完成记录，取消肥料提醒并清空常用时长。</p>
      <p>保留 UID、昵称、星空码和工具设置。其他账号和云端备份不受影响。</p>
      <p class="irreversible">重置后无法撤销。</p>
      <div class="actions">
        <button autofocus class="refresh" :disabled="saving" @click="cancel">取消</button>
        <button class="danger" :disabled="disabled" @click="confirm">{{ saving ? '正在重置…' : all ? '确认重置当前账号' : '确认重置图鉴' }}</button>
      </div>
    </dialog>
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
dialog { width: min(310px, 90vw); max-height: 90vh; padding: 16px; overflow: auto; color: var(--ink); background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 16px; }
dialog::backdrop { background: #17203370; }
strong { font-size: 16px; }
p { margin: 9px 0; line-height: 1.55; }
label { display: flex; align-items: center; gap: 7px; font-weight: 700; cursor: pointer; }
input { width: 16px; height: 16px; accent-color: var(--blue-ink); }
.extra { color: var(--ink-2); margin-left: 23px; }
.irreversible { color: var(--coral-ink); }
dialog .actions { margin: 12px 0 0; }
dialog button { min-height: 34px; flex: 1 0 auto; }
</style>
