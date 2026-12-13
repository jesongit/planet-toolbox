<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { cookingWarning } from '../startup'

type CookingState = { ready: boolean; rounds: number; confirmQuality: boolean }
const rounds = ref(1)
const confirmQuality = ref(false)
const busy = ref(true)
const warning = ref('')

async function sync(next?: number, quality = confirmQuality.value) {
  busy.value = true
  try {
    const state = next === undefined
      ? await invoke<CookingState>('cooking_status')
      : await invoke<CookingState>('cooking_configure', { rounds: next, confirmQuality: quality })
    rounds.value = state.rounds
    confirmQuality.value = state.confirmQuality
    warning.value = state.ready ? '' : cookingWarning
  } catch (reason) {
    warning.value = typeof reason === 'string' ? reason : '无法同步烹饪设置，请重试。'
  } finally {
    busy.value = false
  }
}
function change(event: Event) {
  const select = event.target as HTMLSelectElement
  const next = Number(select.value)
  select.value = String(rounds.value)
  void sync(next)
}
onMounted(() => { if (isTauri()) void sync() })
</script>

<template>
  <section class="cooking" aria-label="自动烹饪">
    <h2>自动烹饪</h2>
    <div class="panel">
      <div class="row">
        <select :value="rounds" :disabled="busy" aria-label="烹饪轮数" @change="change">
          <option v-for="n in 5" :key="n" :value="n">{{ n }} 轮</option>
          <option :value="0">不限</option>
        </select>
        <label>自动确认高品质食材
          <button role="switch" aria-label="自动确认高品质食材" :aria-checked="confirmQuality" :disabled="busy" @click="sync(rounds, !confirmQuality)" />
        </label>
      </div>
      <div class="row">
        <span>游戏中按 <kbd>Alt + E</kbd> 开始，再按停止</span>
      </div>
      <small v-if="warning" class="warning" role="alert">{{ warning }}</small>
    </div>
  </section>
</template>

<style scoped>
h2 { font-size: 13px; margin: 8px 5px 4px; color: var(--ink-2); }
.panel { padding: 9px 12px; font-size: 12px; color: var(--ink-2); background: color-mix(in srgb, var(--paper-card) 90%, transparent); border: 1px solid var(--line-strong); border-radius: 16px; }
.row { display: flex; align-items: center; gap: 5px; justify-content: space-between; flex-wrap: wrap; }
.row + .row { margin-top: 7px; }
label { display: flex; align-items: center; gap: 7px; cursor: pointer; }
button[role=switch] { min-height: 20px; width: 36px; padding: 3px; background: var(--line-strong); }
button[aria-checked=true] { background: var(--blue-book); }
button[role=switch]::after { content: ''; display: block; background: white; border-radius: 50%; width: 14px; height: 14px; }
button[aria-checked=true]::after { transform: translateX(16px); }
select { padding: 0 4px; height: 30px; border: 1px solid var(--line-strong); font-size: 13px; }
span { white-space: nowrap; }
kbd { font-size: 12px; }
.warning { display: block; margin-top: 5px; font-size: 12px; }
</style>
