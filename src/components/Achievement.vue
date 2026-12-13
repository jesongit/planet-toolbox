<script setup lang="ts">
import { computed, ref, watch } from 'vue'
const props = defineProps<{ name: string; targets: number[]; value: number }>()
const emit = defineEmits<{ mark: [number] }>()
const level = ref(props.value)
watch(() => props.value, value => { level.value = value })
const percent = computed(() => `${100 * level.value / props.targets.length}%`)
function commit() {
  emit('mark', level.value)
  level.value = props.value
}
</script>
<template>
  <div class="achievement" :class="{ complete: level === targets.length }">
    <div class="caption"><b>{{ level === targets.length ? '✓ 已完成' : `下一档 · ${targets[level]}` }}</b><span>{{ level }} / {{ targets.length }} 档</span></div>
    <div class="rail" :style="{ '--progress': percent }">
      <input v-model.number="level" type="range" :aria-label="name + ' 完成档位'" :aria-valuetext="`已完成 ${level} 档`" min="0" :max="targets.length" step="1" @change="commit" />
      <div class="points" aria-hidden="true"><span v-for="(n,i) in [0,...targets]" :key="i" :class="{ reached: i <= level }" :style="{ left: 100*i/targets.length + '%' }">{{ n }}</span></div>
    </div>
  </div>
</template>
<style scoped>
.achievement { --tone: var(--blue-book); padding: 0 13px 8px; font-variant-numeric: tabular-nums; }
.complete { --tone: var(--green-dark); }
.caption { display: flex; justify-content: space-between; font-size: 12px; color: var(--ink-2); }
b, .reached { color: var(--tone); }
.rail { margin: 0 9px; }
input { display: block; width: 100%; margin: 0; padding: 0; appearance: none; height: 22px; cursor: pointer; }
input::-webkit-slider-runnable-track { height: 6px; border-radius: 10px; background: linear-gradient(to right, var(--tone) var(--progress), var(--line-strong) var(--progress)); }
input::-webkit-slider-thumb { appearance: none; width: 15px; height: 15px; margin-top: -4.5px; border-radius: 50%; background: var(--tone); border: 2px solid var(--paper-card); box-shadow: 0 1px 4px #47331f45; }
.points { margin: 0 7.5px; height: 15px; position: relative; font-size: 11px; color: var(--ink-2); }
.points span { position: absolute; transform: translateX(-50%); }
.points span:last-child { left: auto !important; right: -7px; transform: none; }
input:focus-visible { outline: 2px solid var(--blue-book); outline-offset: 1px; border-radius: 9px; }
.reached { font-weight: bold; }
</style>
