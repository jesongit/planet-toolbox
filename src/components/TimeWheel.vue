<script setup lang="ts">
import { digits } from '../fertilizer'
const props = defineProps<{ unit: string; count: number }>()
const value = defineModel<number>({ required: true })
const wrap = (n: number) => (n % props.count + props.count) % props.count
function step(delta: number) { value.value = wrap(value.value + delta) }
let lastY = 0, dragged = false
function begin(e: PointerEvent) {
  if (e.button !== 0) return
  const el = e.currentTarget as HTMLElement
  el.setPointerCapture(e.pointerId)
  el.focus()
  lastY = e.clientY
  dragged = false
}
function drag(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement
  if (!el.hasPointerCapture(e.pointerId)) return
  const height = el.getBoundingClientRect().height / 3
  const delta = Math.trunc((lastY - e.clientY) / height)
  if (!delta) return
  dragged = true
  lastY -= delta * height
  step(delta)
}
function end(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement
  if (dragged || !el.hasPointerCapture(e.pointerId)) return
  const rect = el.getBoundingClientRect()
  step(Math.max(-1, Math.min(1, Math.floor(3 * (e.clientY - rect.top) / rect.height) - 1)))
}
</script>
<template>
  <div class="wheel" role="spinbutton" tabindex="0" :aria-label="unit" :aria-valuemin="0" :aria-valuemax="count - 1" :aria-valuenow="value"
    @wheel.prevent="step(Math.sign($event.deltaY))" @keydown.up.prevent="step(1)" @keydown.down.prevent="step(-1)"
    @pointerdown="begin" @pointermove="drag" @pointerup="end">
    <span v-for="n in [-1, 0, 1]" :key="n" aria-hidden="true">{{ digits(wrap(value + n)) }}</span>
  </div>
</template>
<style scoped>
.wheel { width: 70px; text-align: center; cursor: ns-resize; user-select: none; touch-action: none; border-radius: 12px; font-variant-numeric: tabular-nums; }
span { display: block; height: 34px; line-height: 34px; color: var(--ink-muted); font-size: 16px; }
span:nth-child(2) { font-size: 24px; color: var(--ink); font-weight: 750; }
</style>
