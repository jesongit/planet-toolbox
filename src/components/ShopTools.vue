<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { preserveBackups } from '../updates'
const choices = [['meat', '肉'], ['egg', '蛋'], ['milk', '奶']] as const
type Config = Record<typeof choices[number][0], boolean> & { count: number }
type Status = { ready: boolean; running: boolean; config: Config; message: string }
const key = 'xingjian.toolbox.shop.buy'
const config = ref<Config>({ meat: true, egg: false, milk: false, count: 1 })
const draft = ref<string>()
const busy = ref(false), running = ref(false), warning = ref(''), status = ref('')
function sync(state: Status) {
  config.value = state.config
  running.value = state.running
  if (state.running) draft.value = undefined
  status.value = state.ready ? state.message : 'Alt+B 已被占用，请调整后重启工具箱'
}
async function configure(next: Config) {
  if (running.value || busy.value) return
  if (!choices.some(([key]) => next[key])) { warning.value = '请至少选择一种商品'; return }
  busy.value = true
  try {
    if (isTauri()) sync(await invoke<Status>('shop_buy_configure', { config: next }))
    else config.value = next
    warning.value = ''
    try { localStorage.setItem(key, JSON.stringify(config.value)) }
    catch { warning.value = '本次设置已生效，重启后可能无法恢复' }
  } catch { warning.value = '配置未生效，请停止购买后重试' }
  finally { busy.value = false }
}
function commit() {
  const value = draft.value
  draft.value = undefined
  if (value === undefined) return
  if (!/^\d{1,6}$/.test(value)) { warning.value = '请输入 0 至 999999 的整数'; return }
  void configure({ ...config.value, count: Number(value) })
}
let disposed = false, stop: (() => void) | undefined
onMounted(async () => {
  try {
    if (isTauri()) {
      stop = await listen<Status>('shop-buy-status', e => sync(e.payload))
      if (disposed) { stop(); return }
      const state = await invoke<Status>('shop_buy_status')
      if (state.running) { sync(state); return }
    }
    const saved = localStorage.getItem(key)
    const next = saved === null ? config.value : JSON.parse(saved)
    if (!Number.isInteger(next.count) || next.count < 0 || next.count > 999999 ||
        choices.some(([k]) => typeof next[k] !== 'boolean')) throw Error()
    await configure(next)
  } catch { preserveBackups(); warning.value = '无法恢复自动购买，请重新设置后再开始' }
})
onUnmounted(() => { disposed = true; stop?.() })
</script>
<template>
  <section aria-label="格连商店">
    <h2>格连商店 · 自动购买 <span><kbd>Alt+B</kbd> 开始 / 停止</span></h2>
    <div class="panel">
      <div class="row">
        <label v-for="[key, name] in choices" :key="key"><input type="checkbox" :checked="config[key]" :disabled="busy || running"
          @change="configure({ ...config, [key]: !config[key] }); ($event.target as HTMLInputElement).checked = config[key]" />{{ name }}</label>
        <label>每种购买<input type="text" inputmode="numeric" aria-label="每种购买次数" :value="draft ?? config.count" :disabled="busy || running"
          @input="draft = ($event.target as HTMLInputElement).value" @blur="commit" @keydown.enter="($event.target as HTMLInputElement).blur()" @keydown.esc="draft = undefined" />件</label>
      </div>
      <small>在「杂货小物」页启动，填 0 会花光可用金币</small>
      <small v-if="warning || status" role="status" :class="{warning}">{{ warning || status }}</small>
    </div>
  </section>
</template>
<style scoped>
h2, .row, label { display: flex; align-items: center; gap: 5px; }
h2, .row { justify-content: space-between; flex-wrap: wrap; }
h2 { margin: 8px 5px 4px; font-size: 13px; color: var(--ink-2); }
span, kbd { font-size: 12px; font-weight: normal; }
.panel { display: grid; gap: 7px; background: color-mix(in srgb, var(--paper-card) 90%, transparent); border: 1px solid var(--line-strong); border-radius: 16px; padding: 9px 12px; color: var(--ink-2); font-size: 13px; }
input[type=text] { width: 65px; min-width: 0; border: 1px solid var(--line-strong); border-radius: 7px; height: 27px; padding: 0 5px; font-size: 13px; }

input[type=checkbox] { width: 16px; height: 16px; accent-color: var(--blue-book); margin: 0; }
small { line-height: 1.55; font-size: 12px; overflow-wrap: anywhere; }
</style>
