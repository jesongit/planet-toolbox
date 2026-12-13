<script setup lang="ts">
import { ref } from 'vue'
import type { Item } from '../model'

defineProps<{ item: Item }>()
const failed = ref('')
</script>

<template>
  <span class="item-icon" aria-hidden="true">
    <img v-if="item.icon && failed !== item.icon" :src="item.icon" alt="" loading="lazy" @error="failed = item.icon" />
    <svg v-else-if="item.targets" viewBox="0 0 24 24" width="25" height="25" fill="none" stroke="var(--gold)" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
      <path d="M6 3h12v5c0 5-2.5 8-6 8s-6-3-6-8z" fill="var(--yellow-soft)" />
      <path d="M6 5H2q0 7 5 7M18 5h4q0 7-5 7m-5 4v5m-4 0h8" />
      <path d="m12 6 1 2 2 .3-1.5 1.5.3 2.2-1.8-1-1.8 1 .3-2.2L9 8.3l2-.3z" stroke="none" fill="var(--gold)" />
    </svg>
    <template v-else>{{ item.name.slice(0, 1) }}</template>
  </span>
</template>
