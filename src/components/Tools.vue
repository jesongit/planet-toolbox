<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch, watchEffect } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { digits, duration, readReminder, startReminder, type Reminder } from '../fertilizer'
import { flushRecords, reminderRecord } from '../records'
import TimeWheel from './TimeWheel.vue'
import AutoCooking from './AutoCooking.vue'
import ShopTools from './ShopTools.vue'
import Experience from './Experience.vue'
import Gather from './Gather.vue'
import Enhanced from './Enhanced.vue'
import type { Marks, useJournal } from './useJournal'
import type { GameRecord } from '../collection-extras'
import { features, useExperience } from '../experience'
import { update } from '../updates'
import { useCookingStatus } from '../cooking-status'

const enhancedAvailable = ref(false)
const pages = computed(() => enhancedAvailable.value ? ['常规', '优化', '增强'] : ['常规', '优化'])
onMounted(async () => {
  if (isTauri()) enhancedAvailable.value = await invoke<boolean>('enhanced_available').catch(() => false)
})
const page = ref('常规')
const props = defineProps<{ visible: boolean; resetting: boolean; marks: Marks; gameRecord?: GameRecord; canShare: boolean; applyGame: ReturnType<typeof useJournal>['applyGame'] }>()
const emit = defineEmits<{ notify: [text: string] }>()
const experience = useExperience(invoke)
const cooking = useCookingStatus(invoke)
// Native settings are restored during update_ready. Never race that handoff with a stale default read.
watch([() => update.startupFinished, () => props.visible], ([started, visible], [wasStarted], cleanup) => {
  if (!started || !isTauri()) return
  if (!wasStarted) {
    void experience.refresh()
    void cooking.refresh()
  }
  if (!visible) return
  function sync() {
    if (document.hidden) return
    void experience.refresh()
    void cooking.refresh()
  }
  if (wasStarted) sync()
  document.addEventListener('visibilitychange', sync)
  const timer = window.setInterval(() => {
    if (document.hidden) return
    if (!experience.ready.value || experience.state.value.gather || features.some(([key]) => experience.state.value[key])) void experience.refresh()
    void cooking.refresh()
  }, 1500)
  cleanup(() => {
    clearInterval(timer)
    document.removeEventListener('visibilitychange', sync)
  })
}, { immediate: true })

const state = ref(readReminder(null))
const warning = ref('')
const busy = ref(true)
const hours = ref(0), minutes = ref(30)
const now = ref(Date.now())
const seconds = computed(() => Math.max(0, Math.ceil(((state.value.deadline ?? 0) - now.value) / 1000)))
const due = computed(() => new Date(state.value.deadline ?? 0).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false }))
watchEffect(cleanup => {
  if (!props.visible || !state.value.deadline) return
  now.value = Date.now()
  const id = window.setInterval(() => { now.value = Date.now() }, 1000)
  cleanup(() => clearInterval(id))
})
function select(n: number) {
  hours.value = Math.floor(n / 60)
  minutes.value = n % 60
}
async function save(next: Reminder) {
  state.value = await reminderRecord.update(() => next)
  warning.value = ''
}
async function schedule(deadline: number | null) {
  if (isTauri()) await invoke('fertilizer_set', { deadline })
}
async function syncReminder() {
  state.value = reminderRecord.read()
  select(state.value.recent[0] ?? 30)
  await schedule(state.value.deadline)
  warning.value = ''
}
defineExpose({ busy, syncReminder })
let stop: (() => void) | undefined
onMounted(async () => {
  try {
    await reminderRecord.settled()
    state.value = reminderRecord.read()
    select(state.value.recent[0] ?? 30)
  } catch {
    warning.value = '暂时无法读取肥料发酵提醒，已保留原记录。'
    return
  }
  try {
    if (isTauri()) stop = await listen<number>('fertilizer-confirmed', async e => {
      if (props.resetting) await flushRecords()
      if (e.payload !== state.value.deadline) return
      busy.value = true
      try { await save({ ...state.value, deadline: null }) }
      catch { warning.value = '无法保存确认状态，重启后可能再次提醒。' }
      finally { busy.value = false }
    })
    if (state.value.deadline) await schedule(state.value.deadline)
  } catch {
    warning.value = '提醒服务连接失败，请重启工具箱。'
    emit('notify', warning.value)
    return
  }
  busy.value = false
})
onUnmounted(() => stop?.())
async function change(n: number | null) {
  if (props.resetting || busy.value) return
  busy.value = true
  try {
    const next = n === null ? { ...state.value, deadline: null } : startReminder(state.value.recent, n)
    const previous = state.value
    await save(next)
    try { await schedule(next.deadline) }
    catch {
      try { await save(previous) }
      catch { warning.value = '提醒服务连接失败，请重启后核对已保存的提醒。'; return }
      warning.value = '提醒服务连接失败，已恢复之前的记录。'
      return
    }
    if (n !== null) select(n)
  } catch { warning.value = '提醒保存失败，请检查本机数据和权限后重试。' }
  finally { busy.value = false }
}
</script>
<template>
  <section class="utilities" aria-label="工具">
    <div class="subnav" role="group" aria-label="工具分类">
      <button v-for="label in pages" :key="label" :aria-pressed="page === label" @click="page = label">{{ label }}</button>
    </div>
    <div class="tool-content">
      <div v-show="page === '常规'">
        <h2>肥料发酵提醒</h2>
        <div class="card">
          <template v-if="state.deadline">
            <div class="countdown">
              <small>{{ due }} 提醒</small>
              <strong>{{ seconds ? `${duration(Math.floor(seconds / 60))}:${digits(seconds % 60)}` : '肥料发酵好了' }}</strong>
            </div>
            <button class="action" :disabled="busy" @click="change(null)">{{ seconds ? '取消提醒' : '知道了' }}</button>
          </template>
          <template v-else>
            <div class="picker" title="滚动滚轮、上下拖动或点击相邻数字">
              <TimeWheel v-model="hours" unit="小时" :count="100" />小时
              <TimeWheel v-model="minutes" unit="分钟" :count="60" />分钟
            </div>
            <button class="action" :disabled="busy || !hours && !minutes" @click="change(hours * 60 + minutes)">开始提醒</button>
            <div v-if="state.recent.length" class="recent">最近
              <button v-for="n in state.recent" :key="n" class="soft" :disabled="busy" :title="`立即开始 ${Math.floor(n / 60)} 小时 ${n % 60} 分钟提醒`" @click="change(n)">{{ duration(n) }}</button>
            </div>
          </template>
          <p v-if="warning" role="alert">{{ warning }}</p>
        </div>
        <AutoCooking v-if="visible && page === '常规'" :cooking="cooking" />
        <ShopTools />
      </div>
      <div v-show="page === '优化'">
        <Gather v-if="visible && page === '优化'" :experience="experience" />
        <Experience :experience="experience" @notify="emit('notify', $event)" />
      </div>
      <Enhanced v-if="enhancedAvailable" v-show="page === '增强'" :marks="marks" :apply-game="applyGame" :resetting="resetting"
        :can-share="canShare" :game-record="gameRecord" :deadline="state.deadline" />
    </div>
  </section>
</template>
<style scoped>
.browse .utilities { flex: 1 1 0; min-height: 0; display: flex; flex-direction: column; }
.subnav { flex-shrink: 0; }
.tool-content { min-height: 0; overflow-y: auto; padding: 0 3px 8px; }
h2 { font-size: 13px; margin: 5px 5px 4px; color: var(--ink-2); }
.card { background: color-mix(in srgb, var(--paper-card) 90%, transparent); border: 1px solid var(--line-strong); border-radius: 16px; padding: 10px 14px; display: grid; gap: 10px; }
.picker, .recent, .countdown { display: flex; align-items: center; justify-content: center; gap: 6px; color: var(--ink-2); font-size: 13px; }
.picker { background: linear-gradient(transparent 33.33%, var(--blue-soft) 33.33% 66.67%, transparent 66.67%); }
.countdown { min-height: 102px; flex-direction: column; }
strong { font-size: 28px; font-variant-numeric: tabular-nums; color: var(--ink); }
.action { background: var(--yellow); color: #493c2e; min-height: 34px; }
.action:hover:enabled { background: var(--yellow-hover); color: #493c2e; }
.recent { justify-content: flex-start; white-space: nowrap; }
.recent button { flex: 1; max-width: 76px; padding: 0 3px; font-variant-numeric: tabular-nums; }
p { color: var(--gold); font-size: 13px; }
</style>
