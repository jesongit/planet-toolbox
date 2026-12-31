<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { planet } from '../planet-update'
import { preserveBackups, update } from '../updates'
import WindowPin from './WindowPin.vue'
import { pinned, pinBusy, restorePin } from '../window-pin'
import DownloadProgress from './DownloadProgress.vue'

defineEmits<{ retry: [] }>()
const native = isTauri()
const windowError = ref('')
try { if (localStorage.getItem('xingjian.toolbox.theme') === 'night') document.documentElement.dataset.theme = 'night' } catch { preserveBackups() }
async function pinNotice(message:string) {
  try { if(await invoke<boolean>('toolbox_notice',{message}))return } catch {}
  windowError.value=message
}
async function hide() {
  try { await invoke('hide_window') }
  catch { windowError.value = '无法收起窗口，请从托盘退出工具箱。' }
}
async function exit() {
  try { await invoke('request_exit') }
  catch { windowError.value = '请右键点击托盘中的工具箱图标，选择「退出」。' }
}
function key(event: KeyboardEvent) {
  if (event.key === 'Escape' && !pinned.value && !pinBusy.value) void hide()
}
let disposed = false, stop: (() => void) | undefined
onMounted(() => {
  if (!native) return
  void restorePin().then(ok => { if (!ok) windowError.value = '无法恢复置顶状态' })
  window.addEventListener('keydown', key)
  // 资料页尚未加载手账，没有待写入的记录。
  void listen('toolbox-before-exit', () => {
    if (!disposed) void invoke('finish_exit').catch(() => { windowError.value = '无法立即退出，请稍候。' })
  }).then(unlisten => {
    if (disposed) unlisten()
    else stop = unlisten
  }).catch(() => { /* 原生托盘退出仍有超时兜底 */ })
})
onUnmounted(() => {
  disposed = true
  stop?.()
  window.removeEventListener('keydown', key)
})
</script>

<template>
  <main style="--opacity: 100%">
    <header data-tauri-drag-region>
      <h1 data-tauri-drag-region title="拖动窗口"><img class="brand" src="/brand/brand-wordmark-v3-280.webp" alt="星布谷星笺" /><span>工具箱</span></h1>
      <WindowPin v-if="native" @notify="pinNotice" />
    </header>
    <section>
      <div v-if="planet.error" role="alert">
        <h2>游戏资料未就绪</h2>
        <p>{{ planet.error }}</p>
        <button v-if="native" class="soft" :disabled="planet.busy" @click="$emit('retry')">重新尝试</button>
      </div>
      <div v-else>
        <div role="status"><h2>{{ planet.status || '正在打开工具箱' }}</h2></div>
        <DownloadProgress v-if="planet.progress" label="游戏资料下载进度" :downloaded="planet.progress.downloaded" :total="planet.progress.total" />
        <progress v-else aria-label="准备游戏资料" />
      </div>
      <p v-if="update.recovery" class="warning" role="alert">{{ update.recovery }}</p>
      <p v-if="windowError" class="warning" role="alert">{{ windowError }}</p>
    </section>
    <button v-if="native" class="refresh exit" @click="exit">退出工具箱</button>
  </main>
</template>

<style scoped>
section { min-height: 0; flex: 1; overflow-y: auto; padding: 12px; display: flex; flex-direction: column; text-align: center; overflow-wrap: anywhere; }
section::before, section::after { content: ''; flex: 1; }
h2 { font: 700 16px/1.6 var(--font-heading); color: var(--blue-ink); }
progress { width: 80%; height: 8px; accent-color: var(--blue-book); margin-top: 14px; }
p { margin: 12px 0; white-space: pre-wrap; }
section button { padding: 0 20px; min-height: 36px; background: var(--yellow-soft); }
.exit { align-self: center; }
</style>
