<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { deferUpdate, installUpdate, promptedRelease as release, skipUpdate, update } from '../updates'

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
        <button autofocus aria-label="关闭本次更新提示" title="关闭本次提示" @click="deferUpdate">×</button>
      </div>
      <small>当前版本 v{{ release.current }} · 更新包 {{ (release.size / 1048576).toFixed(2) }} MiB</small>
      <div class="details" tabindex="0">
        <p v-if="release.notes">{{ release.notes }}</p>
        <p v-if="update.skipError || update.installError" class="warning" role="alert">{{ update.skipError || update.installError }}</p>
        <p v-if="update.installing" role="status">{{ update.status }}</p>
        <progress v-if="update.progress?.phase === 'downloading'" aria-label="更新下载进度" :value="update.progress.downloaded" :max="update.progress.total || 1" />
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
.details { overflow: auto; overscroll-behavior: contain; font-size: 13px; line-height: 1.65; }
p { margin: 0; white-space: pre-wrap; }
p + p { margin-top: 8px; }
progress { width: 100%; }
.actions button { flex: 1; min-height: 36px; }
.install { background: var(--yellow); color: #493c2e; }
</style>
