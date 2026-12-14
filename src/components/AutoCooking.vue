<script setup lang="ts">
import { ref, watch } from 'vue'
import type { useCookingStatus } from '../cooking-status'
import { cookingWarning } from '../startup'

const props = defineProps<{ cooking: ReturnType<typeof useCookingStatus> }>()
const { state, warning, busy, configure } = props.cooking
const draft = ref<string>()
watch(busy, locked => { if (locked) draft.value = undefined })
function commit() {
  const value = draft.value
  draft.value = undefined
  if (!value || !/^\d{1,3}$/.test(value) || Number(value) === state.value?.rounds) return
  void configure({ rounds: Number(value) })
}
</script>

<template>
  <section class="cooking" aria-label="自动烹饪">
    <h2>自动烹饪</h2>
    <div class="panel">
      <div class="row">
        <label>次数设置：<input :value="draft ?? state?.rounds ?? 1" :disabled="busy" inputmode="numeric"
          pattern="[0-9]{1,3}" aria-label="烹饪次数" title="0 至 999 次，0 表示无限"
          @input="draft = ($event.target as HTMLInputElement).value" @blur="commit"
          @keydown.enter="($event.target as HTMLInputElement).blur()" @keydown.esc="draft = undefined" /></label>
        <span>0 表示无限</span>
        <span><kbd>Alt + C</kbd> 开始/停止</span>
      </div>
      <div class="row options">
        <label title="开启后自动确认使用高品质食材">是否使用高品质
          <button role="switch" aria-label="是否使用高品质" :aria-checked="state?.confirmQuality ?? false" :disabled="busy" @click="state && configure({ confirmQuality: !state.confirmQuality })" />
        </label>
        <label title="开启后可能消耗不同食材。缺料仍停止，高品质确认单独设置。">食材变化是否继续
          <button role="switch" aria-label="食材变化是否继续" aria-description="开启后可能消耗不同食材，缺料仍停止。"
            :aria-checked="state?.continueOnIngredientChange ?? false" :disabled="busy"
            @click="state && configure({ continueOnIngredientChange: !state.continueOnIngredientChange })" />
        </label>
      </div>
    </div>
    <small v-if="state?.persistenceError || warning || (state && !state.ready)" class="warning" role="alert">{{ state?.persistenceError || warning || cookingWarning }}</small>
  </section>
</template>

<style scoped>
h2 { font-size: 13px; margin: 8px 5px 4px; color: var(--ink-2); }
.panel { padding: 9px 12px; font-size: 12px; color: var(--ink-2); background: color-mix(in srgb, var(--paper-card) 90%, transparent); border: 1px solid var(--line-strong); border-radius: 16px; }
.row, label { display: flex; align-items: center; justify-content: space-between; white-space: nowrap; }
.options { margin-top: 7px; gap: 8px; }
.options label { gap: 5px; cursor: pointer; }
button[role=switch] { min-height: 20px; width: 36px; padding: 3px; background: var(--line-strong); }
button[aria-checked=true] { background: var(--blue-book); }
button[role=switch]::after { content: ''; display: block; background: white; border-radius: 50%; width: 14px; height: 14px; }
button[aria-checked=true]::after { transform: translateX(16px); }
input { width: 42px; text-align: center; padding: 0 3px; height: 26px; border: 1px solid var(--line-strong); border-radius: 7px; font-size: 13px; }
input:invalid { border-color: var(--gold); }
kbd { font-size: 12px; }
small { display: block; margin-top: 5px; font-size: 12px; overflow-wrap: anywhere; }
</style>
