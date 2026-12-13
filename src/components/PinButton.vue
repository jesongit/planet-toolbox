<script setup lang="ts">
defineProps<{ active: boolean; name: string }>()
</script>
<template>
  <button class="pin-item" :title="active ? '取消固定' : '固定到速查'" :aria-label="`${name} ${active ? '取消固定' : '固定到速查'}`" :aria-pressed="active">
    <svg viewBox="0 0 24 24" width="18" :fill="active ? 'currentColor' : 'none'" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <g transform="rotate(36 12 12)"><path d="M6 3h12l-2 3v5l3 3v1H5v-1l3-3V6z"/><path d="M12 15v7"/></g>
    </svg>
  </button>
</template>
