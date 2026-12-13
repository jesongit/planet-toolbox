<script setup lang="ts">
import type { Item } from '../model'

defineProps<{ item: Item; value: number }>()
const emit = defineEmits<{ mark: [value: number] }>()
</script>

<template>
  <div v-if="item.max > 1" class="stars" role="group" :aria-label="`${item.name}，当前 ${value} 星`">
    <button v-for="n in item.max" :key="n" :class="{ lit: n <= value }"
      :aria-pressed="value === n" :aria-label="`${item.name} ${n} 星`" :title="value === n ? '取消标记' : `${n} 星`" @click="emit('mark', value === n ? 0 : n)">
      <svg viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" d="m12 1.8 3 7 7.6.6-5.8 5 1.8 7.4-6.6-4-6.6 4 1.8-7.4-5.8-5 7.6-.6z" /></svg>
    </button>
  </div>
  <button v-else-if="item.max === 1" class="switch-mark" :class="{ recorded: value }" :aria-pressed="!!value"
    :aria-label="`${item.name} ${value ? '取消标记' : '标记'}`" :title="value ? '取消标记' : '标记已收集'" @click="emit('mark', value ? 0 : 1)">
    <svg viewBox="0 0 24 24" width="18" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5" /></svg>
  </button>
</template>
