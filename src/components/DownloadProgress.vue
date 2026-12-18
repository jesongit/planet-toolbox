<script setup lang="ts">
import { computed } from 'vue'
import { downloadDetails } from '../updates'

const props = defineProps<{ label: string; downloaded: number; total: number; images?: boolean }>()
const details = computed(() => downloadDetails(props.downloaded, props.total, props.images))
</script>

<template>
  <div class="download-progress">
    <div class="amount">
      <span>{{ details.text }}</span>
      <span v-if="details.percentage !== null">{{ details.percentage }}%</span>
    </div>
    <progress v-if="details.percentage !== null" :aria-label="label" :max="total" :value="downloaded" />
    <progress v-else :aria-label="label" />
  </div>
</template>

<style scoped>
.download-progress { min-width: 0; margin: 4px 0 8px; font-size: 12px; line-height: 1.5; font-variant-numeric: tabular-nums; }
.amount { display: flex; align-items: baseline; justify-content: space-between; flex-wrap: wrap; gap: 0 8px; }
progress { display: block; width: 100%; height: 8px; margin-top: 3px; accent-color: var(--blue-book); }
</style>
