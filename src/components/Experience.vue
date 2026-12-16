<script setup lang="ts">
import { ref, watch } from 'vue'
import { features, type useExperience } from '../experience'
import { warmCapture } from '../capture-client'
import { update } from '../updates'

const hints: Partial<Record<typeof features[number][0], string>> = {
  feeding: '体力为 0 至 5 时按住 Z 50 毫秒，按设定间隔重复，体力不足标记消失后停止',
  catching: '在光标位置连点鼠标左键，直到捕抓图标消失',
  vault: '连按空格键，直到越障图标消失',
  unlock: '录入右侧「图鉴解锁」「破纪录！星级提升」和带 MAX 的「焕彩个体」弹窗',
  dialogue: '连点底部黄色继续箭头，直到箭头消失，不选择对话分支。光标留在点击处，不移回原位',
  skip: '可独立于自动烹饪使用，支持普通跳过按钮和奇迹盛宴展示页',
  shell: '出现金色贝壳图标时，在光标当前位置连点鼠标左键，直到图标消失',
}
const props = defineProps<{ experience: ReturnType<typeof useExperience> }>()
const { state, ready, saving, warning, toggle } = props.experience
// Native status refreshes while the user types a fractional interval.
const draft = ref<string>()
function editInterval(event: Event) { draft.value = (event.target as HTMLInputElement).value }
function blurInterval(event: Event) { (event.target as HTMLInputElement).blur() }
async function changeInterval(event: Event) {
  const input = event.target as HTMLInputElement
  await props.experience.setFeedSeconds(input.valueAsNumber)
  draft.value = undefined
  input.value = String((state.value.feedIntervalMs ?? 1000) / 1000)
}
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
      <label class="interval" title="普通喂食和自动砍树共用，松开 Z 后等待 0.3 至 60 秒">
        喂食间隔
        <input type="number" aria-label="喂食间隔（秒）" min="0.3" max="60" step="0.1"
          :disabled="!ready || saving" :value="draft ?? (state.feedIntervalMs ?? 1000) / 1000" @input="editInterval" @blur="draft = undefined"
          @change="changeInterval" @keydown.enter="blurInterval" /> 秒
      </label>
      <div class="shortcut" title="游戏前台使用，砍树期间会自动喂食，体力恢复后继续当前步骤">自动砍树 <kbd>Alt + F</kbd> 开始/停止</div>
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
.interval { display: flex; align-items: center; gap: 6px; margin-top: 6px; white-space: nowrap; }
.interval input { width: 74px; min-width: 0; padding: 3px 6px; font: inherit; color: inherit; border: 1px solid var(--line-strong); background: var(--paper-card); border-radius: 7px; }
.shortcut { display: flex; align-items: center; gap: 5px; margin-top: 6px; }
kbd { font-size: 12px; }
</style>
