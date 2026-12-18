<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { deferUpdate, installUpdate, mib, promptedRelease as release, skipUpdate, update } from '../updates'
import DownloadProgress from './DownloadProgress.vue'

const dialog = ref<HTMLDialogElement>()
function sync() {
  const el = dialog.value
  if (!el) return
  if (!release.value) { if (el.open) el.close(); return }
  // Let welcome, backup and other confirmation dialogs finish first.
  if (!document.hidden && document.hasFocus() && !document.querySelector('dialog[open]')) el.showModal()
}
watch(release, sync, { flush: 'post' })
onMounted(() => {
  document.addEventListener('close', sync, true)
  window.addEventListener('focus', sync)
  sync()
})
onUnmounted(() => {
  document.removeEventListener('close', sync, true)
  window.removeEventListener('focus', sync)
})
</script>

<template>
  <dialog ref="dialog" aria-labelledby="update-title" @cancel.prevent="deferUpdate">
    <template v-if="release">
      <div class="heading">
        <img src="/brand/hyg-favicon-48.webp" alt="" width="32" height="32" />
        <h2 id="update-title">发现新版本 v{{ release.version }}</h2>
        <button autofocus aria-label="关闭本次更新提示" title="关闭本次提示" :disabled="update.installing" @click="deferUpdate">×</button>
      </div>
      <small>当前版本 v{{ release.current }}<template v-if="release.size > 0"> · 更新包 {{ mib(release.size) }}</template></small>
      <div v-if="release.notes" class="details" tabindex="0"><p>{{ release.notes }}</p></div>
      <p v-if="update.skipError || update.installError" class="warning" role="alert">{{ update.skipError || update.installError }}</p>
      <div v-if="update.installing" class="install-status">
        <p role="status">{{ update.status }}</p>
        <DownloadProgress v-if="update.progress" label="更新下载进度" :downloaded="update.progress.downloaded" :total="update.progress.total" />
      </div>
      <div class="actions">
        <button :disabled="update.installing || update.checking" @click="skipUpdate">跳过此版本</button>
        <button class="install" :disabled="update.installing || update.checking" @click="installUpdate">{{ update.installing ? '更新中…' : '更新并重启' }}</button>
      </div>
    </template>
  </dialog>
</template>

<style scoped>
dialog { box-sizing: border-box; width: min(380px, 92%); max-height: 92%; padding: 16px; color: var(--ink); background: var(--paper-bg); border: 1px solid var(--line-strong); border-radius: 18px; box-shadow: var(--shadow-hover); overflow-wrap: anywhere; }
dialog[open] { display: flex; flex-direction: column; gap: 10px; }
dialog::backdrop { background: #17233770; }
.heading, .actions { display: flex; gap: 8px; align-items: center; flex: none; }
h2 { font-size: 17px; flex: 1; }
.heading button { width: 30px; height: 30px; font-size: 20px; }
small { color: var(--blue-ink); }
.details { min-height: 0; overflow: auto; overscroll-behavior: contain; font-size: 13px; line-height: 1.65; }
p { margin: 0; white-space: pre-wrap; }
.warning { max-height: 32vh; overflow: auto; font-size: 13px; }
.install-status { flex: none; font-size: 13px; line-height: 1.5; }
.actions button { flex: 1; min-height: 36px; }
.install { background: var(--yellow); color: #493c2e; }
</style>
