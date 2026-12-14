<script setup lang="ts">
import { watch } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { features, useExperience } from '../experience'
import { warmCapture } from '../capture-client'
import { update } from '../updates'

const hints: Partial<Record<typeof features[number][0], string>> = {
  catching: '在光标位置连点鼠标左键，直到捕抓图标消失',
  vault: '连按空格键，直到越障图标消失',
  unlock: '录入右侧「图鉴解锁」和「破纪录！星级提升」弹窗',
  dialogue: '连点底部黄色继续箭头，直到箭头消失，不选择对话分支。光标留在点击处，不移回原位',
  skip: '可独立于自动烹饪使用，支持普通跳过按钮和奇迹盛宴展示页',
  shell: '出现金色贝壳图标时，在光标当前位置连点鼠标左键，直到图标消失',
}
const props = defineProps<{ visible: boolean }>()
const { state, ready, saving, warning, refresh, toggle } = useExperience(invoke)
if (isTauri()) void refresh()
watch(() => state.value.unlock && !update.installing, enabled => {
  if (enabled) void warmCapture().catch(() => {})
})
watch(() => props.visible, (visible, _, cleanup) => {
  if (!visible || !isTauri()) return
  function sync() { if (!document.hidden) void refresh() }
  sync()
  document.addEventListener('visibilitychange', sync)
  const timer = window.setInterval(() => {
    if (!ready.value || features.some(([key]) => state.value[key])) sync()
  }, 1500)
  cleanup(() => {
    clearInterval(timer)
    document.removeEventListener('visibilitychange', sync)
  })
}, { immediate: true })
</script>

<template>
  <section aria-label="体验优化">
    <h2>体验优化</h2>
    <div class="panel">
      <div class="switches">
        <button v-for="[key, label] in features" :key="key" type="button" role="switch"
          :aria-checked="state[key]" :disabled="!ready || saving" :title="hints[key]" @click="toggle(key)">
          {{ label }}
          <span aria-hidden="true"></span>
        </button>
      </div>
      <p>自动跳过可单独使用，支持普通跳过按钮和奇迹盛宴展示页。自动烹饪仅在此开关开启时跳过。</p>
      <p v-if="state.dialogue">自动对话会将光标留在点击处，不移回原位。</p>
      <p>收起工具箱，光标留在游戏内。</p>
      <p v-if="warning || state.message" role="status">{{ warning || state.message }}</p>
    </div>
  </section>
</template>

<style scoped>
h2 { font-size: 13px; margin: 8px 5px 4px; color: var(--ink-2); }
.panel { padding: 6px 12px 9px; font-size: 12px; color: var(--ink-2); background: color-mix(in srgb, var(--paper-card) 90%, transparent); border: 1px solid var(--line-strong); border-radius: 16px; }
.switches { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px 24px; }
button { display: flex; align-items: center; justify-content: space-between; gap: 5px; font-size: 12px; padding: 0; font-weight: 500; }
button:hover:enabled { background: transparent; }
span { flex-shrink: 0; border-radius: var(--radius-pill); width: 36px; padding: 3px; background: var(--line-strong); }
span::after { content: ''; display: block; background: white; border-radius: 50%; width: 14px; height: 14px; }
[aria-checked=true] span { background: var(--blue-book); }
[aria-checked=true] span::after { transform: translateX(16px); }
p { margin: 4px 0 0; line-height: 1.4; overflow-wrap: anywhere; }
[role=status] { color: var(--gold); }
</style>
