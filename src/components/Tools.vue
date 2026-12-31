<script setup lang="ts">
import { computed, defineAsyncComponent, inject, onMounted, ref, watch, watchEffect } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { digits, duration } from '../fertilizer'
import type { AccountTools } from '../records'
import { useAccountReminder } from './useAccountReminder'
import { bindMessage, selectJournalKey } from './journalAccounts'
import TimeWheel from './TimeWheel.vue'
import AutoCooking from './AutoCooking.vue'
import ShopTools from './ShopTools.vue'
import Experience from './Experience.vue'
import Gather from './Gather.vue'
import Enhanced from './Enhanced.vue'
import CreatureNeeds from './CreatureNeeds.vue'
import type { Marks, useJournal } from './useJournal'
import type { GameRecord } from '../collection-extras'
import { features, useExperience } from '../experience'
import { update } from '../updates'
import { useCookingStatus } from '../cooking-status'
import { toolPages } from './useBrowse'

const Islands = defineAsyncComponent(() => import('../Islands.vue'))

const enhancedAvailable = ref(false)
const selectJournal = inject(selectJournalKey)!
const enhanced = ref<InstanceType<typeof Enhanced>>()
const pages = computed(() => toolPages(enhancedAvailable.value))
onMounted(async () => {
  if (isTauri()) enhancedAvailable.value = await invoke<boolean>('enhanced_available').catch(() => false)
  if (props.waitForPlayer && !enhancedAvailable.value) void selectJournal()
})
const page = ref('常规')
const props = defineProps<{ gardenVisible:boolean; waitForPlayer: boolean; account?: AccountTools; accountWarning?: string; visible: boolean; resetting: boolean; marks: Marks; gameRecord?: GameRecord; canShare: boolean; applyGame: ReturnType<typeof useJournal>['applyGame'] }>()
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

const hours = ref(0), minutes = ref(30)
const { state, warning, busy, syncReminder, change } = useAccountReminder({
  account: () => props.account,
  resetting: () => props.resetting,
  select,
  notify: text => emit('notify', text),
  schedule: async deadline => { if (isTauri()) await invoke('fertilizer_set', { deadline }) },
  listen: async confirm => isTauri() ? listen<number>('fertilizer-confirmed', e => { void confirm(e.payload) }) : () => {},
})
defineExpose({ busy, syncReminder, enhanced })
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
</script>
<template>
  <section class="utilities" aria-label="工具">
    <div class="subnav" role="group" aria-label="工具分类">
      <button v-for="label in pages" :key="label" :aria-pressed="page === label" @click="page = label">{{ label }}</button>
    </div>
    <Islands v-if="visible && page === '探索'" explore />
    <div v-show="page !== '探索'" class="tool-content">
      <div v-show="page === '常规'">
        <h2>肥料发酵提醒</h2>
        <div v-if="!account" class="card">
          <p role="status">{{ accountWarning || bindMessage }}</p>
          <p v-if="warning" role="alert">{{ warning }}</p>
        </div>
        <div v-else :key="account.uid" class="card">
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
        <CreatureNeeds v-if="enhancedAvailable" :account="account" :marks="marks" :resetting="resetting"
          :warning="accountWarning" @rejected="(uid,reason) => enhanced?.bindingRejected(uid,reason)" />
      </div>
      <div v-show="page === '优化'">
        <Gather v-if="visible && page === '优化'" :experience="experience" />
        <Experience :experience="experience" @notify="emit('notify', $event)" />
      </div>
      <Enhanced v-if="enhancedAvailable" :garden-visible="gardenVisible" ref="enhanced" v-show="page === '增强'" :wait-for-player="waitForPlayer" :marks="marks" :apply-game="applyGame" :resetting="resetting"
        :journal-uid="account?.uid ?? ''" :can-share="canShare" :game-record="gameRecord" :deadline="state.deadline" />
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
