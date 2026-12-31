<script setup lang="ts">
import { pinned, pinBusy, togglePin } from '../window-pin'
const emit = defineEmits<{ notify:[message:string] }>()
</script>
<template>
  <button class="soft pin-item" :disabled="pinBusy" :aria-pressed="pinned" aria-label="窗口置顶"
    :title="pinned ? '取消置顶 · Alt+Q 收起' : '置顶工具箱 · 切回游戏保持显示'"
    @click="togglePin(message => emit('notify',message))">
    <svg viewBox="0 0 24 24" width="18" :fill="pinned ? 'currentColor' : 'none'" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <g :transform="pinned ? undefined : 'rotate(36 12 12)'"><path d="M6 3h12l-2 3v5l3 3v1H5v-1l3-3V6z"/><path d="M12 15v7"/></g>
    </svg>
  </button>
</template>
