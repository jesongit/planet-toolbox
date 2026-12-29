<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref } from 'vue'
import { addDaily, dailyPeriod, dailyTasks, moveDaily, readDaily, removeDaily, toggleDaily } from '../daily'
import type { AccountTools } from '../records'
import { journalTrace } from '../journal-actions'
import { bindMessage } from './journalAccounts'
const props = defineProps<{ account?: AccountTools; accountWarning?: string }>()
const emit = defineEmits<{ notify: [text: string] }>()
// App 按账号重新挂载本页。拖拽、二次确认和排队中的写入都只属于挂载时的手账。
const account = props.account
const unavailable = computed(() => !account ? props.accountWarning || bindMessage : '')
function writable() {
  if (account && props.account === account && !disposed) return true
  if (!disposed) {
    const log = journalTrace()
    log('account_daily')
    log(unavailable.value === bindMessage ? 'account_unbound' : 'account_blocked')
    emit('notify', unavailable.value)
  }
  return false
}
async function save(change: Parameters<AccountTools['daily']['update']>[0], failure: string) {
  if (!writable() || !account) return false
  const log = journalTrace()
  log('account_daily')
  const current = () => !disposed && props.account === account
  try {
    await account.daily.update(change, async () =>
      current() && (!account.verifyPlayer || await account.verifyPlayer()) && current())
    if (!current()) { log('account_stale'); return false }
    warning.value = ''
    sync()
    log('account_saved')
    return true
  } catch {
    if (!current()) { log('account_stale'); return false }
    log('account_write_failed')
    warning.value = failure
    emit('notify', failure)
    return false
  }
}
const state = ref(readDaily(null))
const warning = ref('')
const editing = ref(false), adding = ref(false), draft = ref('')
const field = ref<HTMLInputElement>(), list = ref<HTMLElement>()
const tasks = computed(() => dailyTasks(state.value).filter(name => editing.value || state.value.visible.includes(name)))
const pending = ref(''), removing = ref(false)
function disarm() { pending.value = ''; cancelDrag() }
const dragging = ref(''), target = ref('')
const movingDown = computed(() => tasks.value.indexOf(dragging.value) < tasks.value.indexOf(target.value))
let pointer = -1, frame = 0, y = 0
function cancelDrag() {
  cancelAnimationFrame(frame)
  frame = 0
  if (pointer !== -1 && list.value?.hasPointerCapture(pointer)) list.value.releasePointerCapture(pointer)
  pointer = -1
  dragging.value = target.value = ''
}
function locateTarget() {
  const rows = list.value!.children
  let distance = Infinity
  for (let i = 0; i < tasks.value.length; i++) {
    const rect = rows[i].getBoundingClientRect()
    const delta = Math.abs(y - rect.top - rect.height / 2)
    if (delta < distance) { distance = delta; target.value = tasks.value[i] }
  }
}
function scrollDrag() {
  const el = list.value
  if (!el || !dragging.value) return
  const { top, bottom } = el.getBoundingClientRect()
  const step = y < top + 20 ? -6 : y > bottom - 20 ? 6 : 0
  if (step) { el.scrollTop += step; locateTarget() }
  frame = requestAnimationFrame(scrollDrag)
}
function startDrag(event: PointerEvent, task: string) {
  if (event.button !== 0 || !event.isPrimary || removing.value || !list.value || !account) return
  disarm()
  pointer = event.pointerId
  list.value.setPointerCapture(pointer)
  dragging.value = target.value = task
  y = event.clientY
}
function trackDrag(event: PointerEvent) {
  if (event.pointerId !== pointer) return
  // 轻点列表边缘的任务不触发滚动或换位。
  if (!frame && Math.abs(event.clientY - y) < 4) return
  if (!frame) frame = requestAnimationFrame(scrollDrag)
  y = event.clientY
  locateTarget()
}
function drop(event: PointerEvent) {
  if (event.pointerId !== pointer) return
  trackDrag(event)
  const from = dragging.value, to = target.value
  cancelDrag()
  void move(from, to)
}
async function move(from: string, to?: string) {
  if (!to || from === to || removing.value) return
  if (await save(current => moveDaily(current, from, to), '排序保存失败，请检查本机数据和权限后重试')) {
    await nextTick()
    list.value?.children[tasks.value.indexOf(from)]?.scrollIntoView({ block: 'nearest' })
  }
}
function removalLabel(name: string) {
  return pending.value === name ? `再次点击确认删除「${name}」` : `删除「${name}」`
}
const completed = computed(() => state.value.visible.filter(name => state.value.done.includes(name)).length)
const checked = (name: string) => (editing.value ? state.value.visible : state.value.done).includes(name)
let timer: number
function sync() {
  clearTimeout(timer)
  if (!account || disposed) return
  const now = Date.now()
  timer = window.setTimeout(sync, Math.max(1, Date.parse(dailyPeriod(now).resetAt) - now))
  try { state.value = account.daily.read() }
  catch {
    const log = journalTrace()
    log('account_daily')
    log('account_read_failed')
    const message = '每日记录读取失败，已暂停写入'
    if (warning.value !== message) emit('notify', message)
    warning.value = message
  }
}
let disposed = false
void account?.daily.settled().then(() => {
  if (disposed) return
  sync()
  window.addEventListener('focus', sync)
  window.addEventListener('blur', disarm)
  document.addEventListener('visibilitychange', disarm)
  document.addEventListener('visibilitychange', sync)
})
onUnmounted(() => {
  cancelDrag()
  disposed = true
  clearTimeout(timer)
  window.removeEventListener('focus', sync)
  window.removeEventListener('blur', disarm)
  document.removeEventListener('visibilitychange', disarm)
  document.removeEventListener('visibilitychange', sync)
})
// 连点时下一行会移到原按钮下方，防止同一串点击继续删除。
let ignoreClicksUntil = 0
async function requestRemoval(name: string, event: MouseEvent) {
  if (!editing.value || removing.value || event.detail > 2 || (event.detail && performance.now() < ignoreClicksUntil)) return
  if (pending.value !== name) {
    pending.value = name
    return
  }
  disarm()
  removing.value = true
  try {
    if (await save(current => removeDaily(current, name), '删除失败，请检查本机数据和权限后重试'))
      ignoreClicksUntil = performance.now() + 450
  }
  finally { removing.value = false }
}
async function toggle(name: string) {
  disarm()
  if (removing.value) return
  const edit = editing.value
  await save(current => toggleDaily(current, name, edit), '每日记录读写失败，请检查本机数据和权限后重试')
}
async function add() {
  const input = draft.value
  try { addDaily(state.value, input) }
  catch (e) { warning.value = (e as Error).message; return }
  if (await save(current => addDaily(current, input), '每日记录读写失败，请检查本机数据和权限后重试')) {
    if (draft.value === input) {
      adding.value = false
      draft.value = ''
    }
    list.value?.scrollTo(0, 0)
  }
}
function toggleForm() {
  if (!writable()) return
  disarm()
  adding.value = !adding.value
  warning.value = ''
  if (adding.value) nextTick(() => field.value?.focus())
}
function dismiss() {
  if (dragging.value || pending.value) disarm()
  else if (adding.value) toggleForm()
  else if (editing.value) editing.value = false
  else return false
  return true
}
defineExpose({ dismiss })
</script>
<template>
  <section class="daily" aria-label="每日任务">
    <div class="heading">
      <strong aria-live="polite">{{ editing ? '已选择' : '已完成' }} <b>{{ editing ? state.visible.length : completed }}</b> / {{ editing ? tasks.length : state.visible.length }}</strong>
      <button :aria-pressed="editing" aria-label="设置展示任务" :title="editing ? '返回每日清单' : '设置展示任务'" @click="disarm(); if (writable()) editing = !editing">
        <svg viewBox="0 0 24 24"><path d="m9.6 2-.5 2.4-2.3 1.3-2.3-.8-2.4 4.2 1.8 1.6v2.6l-1.8 1.6 2.4 4.2 2.3-.8 2.3 1.3.5 2.4h4.8l.5-2.4 2.3-1.3 2.3.8 2.4-4.2-1.8-1.6v-2.6l1.8-1.6-2.4-4.2-2.3.8-2.3-1.3-.5-2.4Z"/><circle cx="12" cy="12" r="3.4"/></svg>
      </button>
      <button aria-label="添加每日任务" :aria-expanded="adding" title="添加每日任务" @click="toggleForm"><svg viewBox="0 0 24 24"><path d="M12 4v16M4 12h16"/></svg></button>
    </div>
    <div role="status" class="announcement">{{ pending ? removalLabel(pending) + '，按 Esc 取消' : '' }}</div>
    <div v-if="!editing" class="track"><div :style="{ width: 100 * completed / (state.visible.length || 1) + '%' }" /></div>
    <form v-if="adding" @submit.prevent="add">
      <input ref="field" v-model="draft" maxlength="40" placeholder="输入任务名称" aria-label="任务名称" @input="warning = ''" />
      <button class="soft" :disabled="!draft.trim()">添加</button><button type="button" @click="toggleForm">取消</button>
    </form>
    <div v-if="unavailable || warning" role="alert" class="warning">{{ unavailable || warning }}</div>
    <div ref="list" class="task-list" @pointermove="trackDrag" @pointerup="drop" @pointercancel="cancelDrag" @lostpointercapture="cancelDrag">
      <div v-for="(task, index) in tasks" :key="task" class="task" :class="{
        done: !editing && checked(task), dragging: dragging === task,
        before: target === task && dragging !== task && !movingDown,
        after: target === task && dragging !== task && movingDown,
      }">
        <button class="grip" :aria-label="`排序「${task}」`" title="上下拖动排序，或按 ↑ ↓ 移动" :disabled="removing || !account"
          @pointerdown="startDrag($event, task)" @keydown.up.stop.prevent="move(task, tasks[index - 1])" @keydown.down.stop.prevent="move(task, tasks[index + 1])">
          <svg viewBox="0 0 16 20" aria-hidden="true"><path d="M5 5h.1M11 5h.1M5 10h.1M11 10h.1M5 15h.1M11 15h.1"/></svg>
        </button>
        <span @pointerdown="startDrag($event, task)">{{ task }}</span>
        <button v-if="editing" type="button" class="remove" :class="{ confirm: pending === task }"
          :aria-label="removalLabel(task)" :title="removalLabel(task)" :disabled="removing"
          @blur="disarm" @keydown.enter="$event.repeat && $event.preventDefault()" @click="requestRemoval(task, $event)">
          <svg v-if="pending === task" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3 2 21h20L12 3Zm0 6v5m0 3v.3"/></svg>
          <svg v-else viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7"/></svg>
        </button>
        <button :aria-label="(editing ? '展示' : '完成') + task" :aria-pressed="checked(task)" :disabled="removing" @click="toggle(task)">
          <svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/><path v-if="checked(task)" d="m7.5 12 3 3 6-6"/></svg>
        </button>
      </div>
      <p v-if="!tasks.length">{{ editing ? '点加号添加任务，同名可恢复预设' : '点齿轮选择任务，或点加号添加' }}</p>
    </div>
    <small>北京时间每天 06:00 重置完成记录</small>
  </section>
</template>
<style scoped>
.browse .daily { flex: 1 1 0; min-height: 0; display: flex; flex-direction: column; }
.heading, form, .task { display: flex; gap: 6px; align-items: center; }
.heading { margin: 5px 2px; }
strong, .task span, input { flex: 1; overflow-wrap: anywhere; }
strong { font-size: 14px; }
b { color: var(--green-dark); font-size: 18px; }
svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; }
.heading button, .task button { width: 28px; height: 28px; min-height: 28px; display: grid; place-items: center; padding: 0; }
.heading button { color: var(--blue-ink); background: var(--blue-soft); }
.heading button[aria-pressed=true], .heading button[aria-expanded=true] { background: var(--blue-book); color: white; }
.track, .track div { height: 5px; border-radius: 5px; background: var(--line-soft); }
.track div { background: var(--green); }
form { margin-top: 6px; }
input { background: var(--paper-card); padding: 6px 10px; border-radius: 8px; }
.task-list { overflow-y: auto; margin: 8px 0; padding: 0 4px 0 0; }
.task .grip, .task span { cursor: grab; touch-action: none; user-select: none; }
.task .grip { width: 20px; }
.grip svg { width: 16px; stroke-width: 3; }
.task.dragging { background: var(--blue-soft); border-color: var(--blue-book); }
.task.before, .task.after { position: relative; }
.task.before::before, .task.after::after { content: ''; position: absolute; left: 4px; right: 4px; height: 3px; border-radius: 3px; background: var(--blue-book); }
.task.before::before { top: -6px; }
.task.after::after { bottom: -6px; }
.task { padding: 5px 6px; border: 1px solid var(--line-soft); background: color-mix(in srgb, var(--paper-card) 74%, transparent); border-radius: 13px; margin-bottom: 7px; font-size: 14px; }
.task svg { width: 22px; height: 22px; }
.task button { color: var(--ink-muted); flex: none; }
.task .remove { color: var(--ink-2); }
.remove svg { width: 17px; height: 17px; }
.task .confirm, .task .confirm:hover:enabled { background: var(--coral-soft); color: var(--coral-ink); }
.confirm svg { width: 20px; height: 20px; stroke-width: 2.2; }
.announcement { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
.task [aria-pressed=true] circle { fill: var(--blue-book); stroke: var(--blue-book); }
.task [aria-pressed=true] path { stroke: white; }
.done [aria-pressed=true] circle { fill: var(--green-dark); stroke: var(--green-dark); }
.done span { color: var(--ink-2); text-decoration: line-through; }
small { margin-top: auto; text-align: center; color: var(--ink-2); font-size: 11px; }
</style>
