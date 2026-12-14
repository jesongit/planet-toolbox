<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type { Item } from '../model'
import { holdMs, startHold } from './radianceHold'

const props = defineProps<{ item: Item; value?: number }>()
const emit = defineEmits<{ mark: [value: number] }>()
const failed = ref('')
const interactive = computed(() => props.item.kind === 'creatures' && props.value !== undefined)
const hint = computed(() => !interactive.value ? undefined : `${props.item.name}，${props.value === 4 ? '已焕彩' : '按住图标或空格、回车键 3 秒解锁焕彩'}`)
const holding = ref(false)
let stop: (() => void) | undefined
function cancel() { stop?.() }
watch([() => props.item.key, () => props.value, interactive], cancel, { flush: 'sync' })
onBeforeUnmount(cancel)

function press(event: PointerEvent | KeyboardEvent) {
  if (!interactive.value || props.value === 4 || holding.value) return
  const button = event.currentTarget as HTMLButtonElement
  if ('pointerId' in event) {
    if (!event.isPrimary || event.button !== 0 || event.buttons !== 1) return
    button.focus({ preventScroll: true })
  } else {
    if (event.key !== ' ' && event.key !== 'Enter') return
    event.preventDefault()
    if (event.repeat || event.isComposing || event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return
  }
  if (document.activeElement !== button) return
  stop = startHold(event, () => emit('mark', 4), () => {
    holding.value = false
    stop = undefined
  })
  holding.value = true
}
</script>

<template>
  <component :is="interactive ? 'button' : 'span'" class="item-icon" :class="{ holding }"
    :type="interactive ? 'button' : undefined" :aria-hidden="interactive ? undefined : true"
    :aria-label="hint" :title="hint" :aria-disabled="interactive && value === 4 || undefined"
    @pointerdown="press" @keydown="press" @contextmenu="interactive && $event.preventDefault()">
    <img v-if="item.icon && failed !== item.icon" :src="item.icon" alt="" draggable="false" loading="lazy" @error="failed = item.icon" />
    <svg v-else-if="item.targets" viewBox="0 0 24 24" width="25" height="25" fill="none" stroke="var(--gold)" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
      <path d="M6 3h12v5c0 5-2.5 8-6 8s-6-3-6-8z" fill="var(--yellow-soft)" />
      <path d="M6 5H2q0 7 5 7M18 5h4q0 7-5 7m-5 4v5m-4 0h8" />
      <path d="m12 6 1 2 2 .3-1.5 1.5.3 2.2-1.8-1-1.8 1 .3-2.2L9 8.3l2-.3z" stroke="none" fill="var(--gold)" />
    </svg>
    <template v-else>{{ item.name.slice(0, 1) }}</template>
  </component>
</template>

<style scoped>
button.item-icon { position: relative; padding: 0; user-select: none; touch-action: none; }
button.item-icon:active:enabled { transform: none; }
button[aria-disabled] { cursor: default; }
.holding::after {
  content: ''; position: absolute; inset: auto 3px 0; height: 4px; border-radius: 4px;
  background: linear-gradient(90deg, #ef558a, #9264eb, #17abb2); transform-origin: left;
  animation: fill v-bind('holdMs + "ms"') linear;
}
@keyframes fill { from { transform: scaleX(0); } }
@media (prefers-reduced-motion: reduce) { .holding::after { animation: none; } }
</style>
