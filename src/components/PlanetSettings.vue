<script setup lang="ts">
import { ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { checkPlanetData, planet } from '../planet-update'
import { update } from '../updates'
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
    <div class="version-row">
      <span>当前资料 data-{{ planet.active }}</span>
      <button class="refresh" :disabled="planet.busy || update.installing" @click="checkPlanetData()">{{ planet.busy ? '检查中…' : '检查资料更新' }}</button>
    </div>
    <small v-if="planet.pending" role="status">data-{{ planet.pending }} 已下载，退出并重新打开工具箱后生效。</small>
    <small v-if="planet.status" role="status">{{ planet.status }}</small>
    <DownloadProgress v-if="planet.progress" label="游戏资料下载进度" :downloaded="planet.progress.downloaded" :total="planet.progress.total" />
    <small v-if="planet.error" class="warning" role="alert">资料检查失败，已保留当前版本。{{ planet.error }}</small>
    <small v-if="unavailable">暂时无法读取离线图片状态</small>
    <template v-else-if="images?.total">
      <small v-if="images.ready === images.total">图片已全部缓存，可离线使用</small>
      <small v-else>{{ images.retrying ? '离线图片等待重试' : '正在下载离线图片' }}</small>
      <DownloadProgress images label="离线图片缓存进度" :downloaded="images.ready" :total="images.total" />
    </template>
    <small v-else>正在读取离线图片状态</small>
  </div>
</template>

<style scoped>
.planet-settings { overflow-wrap: anywhere; }
.version-row { display: flex; gap: 6px; align-items: center; justify-content: space-between; flex-wrap: wrap; min-height: 44px; padding: 6px 0; }
.version-row button { padding: 0 6px; }
small { display: block; line-height: 1.5; margin-bottom: 6px; }
.warning { text-align: left; white-space: pre-wrap; }
</style>
