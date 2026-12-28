<script setup lang="ts">
import { ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { planet } from '../planet-update'
import DownloadProgress from './DownloadProgress.vue'

const props = defineProps<{ visible: boolean }>()
type ImageStatus = { ready: number; total: number; retrying: boolean }
const images = ref<ImageStatus>()
const unavailable = ref(false)

watch(() => props.visible, (visible, _, cleanup) => {
  if (!visible) return
  let disposed = false, timer: number | undefined
  cleanup(() => { disposed = true; clearTimeout(timer) })
  async function refresh() {
    try {
      const status = await invoke<ImageStatus>('planet_image_status')
      if (disposed) return
      images.value = status
      unavailable.value = false
      if (status.total && status.ready === status.total) return
    } catch {
      if (disposed) return
      unavailable.value = true
    }
    timer = window.setTimeout(refresh, 2000)
  }
  void refresh()
}, { immediate: true })
</script>

<template>
  <div class="planet-settings">
    <div class="version-row" role="status">
      <span>游戏资料 <span class="version">data-{{ planet.active }}</span></span>
      <small v-if="planet.pending">data-{{ planet.pending }} 重启生效</small>
      <small v-else-if="planet.busy">{{ planet.status }}</small>
      <small v-else-if="!planet.error && planet.status">已是最新</small>
    </div>
    <DownloadProgress v-if="planet.progress" label="游戏资料下载进度" :downloaded="planet.progress.downloaded" :total="planet.progress.total" />
    <small v-if="planet.error" class="warning" role="alert">{{ planet.upgradeRequired ? '' : '资料检查失败，已保留当前版本。' }}{{ planet.error }}</small>
    <small v-if="unavailable" role="status">暂时无法读取离线图片状态</small>
    <template v-else-if="images?.total && images.ready < images.total">
      <small v-if="images.retrying" role="status">离线图片等待重试</small>
      <DownloadProgress images label="离线图片缓存进度" :downloaded="images.ready" :total="images.total" />
    </template>
  </div>
</template>

<style scoped>
.planet-settings { overflow-wrap: anywhere; border-block: 1px solid var(--line-soft); }
.version-row { display: flex; gap: 4px; align-items: center; justify-content: space-between; flex-wrap: wrap; min-height: 40px; padding: 5px 0; }
.version { color: var(--ink-2); font-size: 13px; }
.planet-settings > small { display: block; margin-bottom: 6px; }
.warning { text-align: left; white-space: pre-wrap; }
</style>
