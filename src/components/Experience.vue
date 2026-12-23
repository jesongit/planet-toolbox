<script setup lang="ts">
import { watch } from 'vue'
import { features, type useExperience } from '../experience'
import { warmCapture } from '../capture-client'
import { update } from '../updates'

const hints: Partial<Record<typeof features[number][0], string>> = {
  feeding: '体力为 0 至 5 且出现奔跑小人时立即按 Z，每次按住 50 毫秒。之后即使小人消失也会逐帧复核并连按，出现酒杯、体力不足标记消失、缺粮或失焦时停止',
  catching: '在光标位置连点鼠标左键，直到捕抓图标消失',
  vault: '连按空格键，直到越障图标消失',
  unlock: '录入右侧「图鉴解锁」「破纪录！星级提升」和带 MAX 的「焕彩个体」弹窗',
  dialogue: '连点底部黄色继续箭头，直到箭头消失，不选择对话分支。光标留在点击处，不移回原位',
  skip: '可独立于自动烹饪使用，支持普通跳过按钮和奇迹盛宴展示页',
  gather: '有访客登上星球时，逐一允许列表中未开启采集的访客收集资源，按 Esc 停止本次操作',
  shell: '出现金色贝壳图标时，在光标当前位置连点鼠标左键，直到图标消失',
}
const props = defineProps<{ experience: ReturnType<typeof useExperience> }>()
const { state, ready, saving, warning, toggle } = props.experience
const emit = defineEmits<{ notify: [text: string] }>()
watch(() => state.value.persistenceError || warning.value || state.value.skipError, text => {
  if (text) emit('notify', text)
}, { immediate: true })
watch(() => state.value.unlock && !update.installing, enabled => {
  if (enabled) void warmCapture().catch(() => {})
})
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
      <div class="shortcut" title="仅限右上角显示「备用」的背包。按行从左到右整组丢出，周围没有空间时自动停止">一键丢东西 <kbd>Alt + F</kbd> 开始/停止 · 备用背包</div>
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
.shortcut { display: flex; align-items: center; gap: 5px; margin-top: 6px; }
kbd { font-size: 12px; }
</style>
