<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref } from 'vue'
import { addDaily, dailyPeriod, dailyTasks, readDaily, removeDaily, toggleDaily } from '../daily'
import { dailyRecord } from '../records'
const state = ref(readDaily(null))
const warning = ref('')
const editing = ref(false), adding = ref(false), draft = ref('')
const field = ref<HTMLInputElement>(), list = ref<HTMLElement>()
const tasks = computed(() => dailyTasks(state.value).filter(name => editing.value || state.value.visible.includes(name)))
const pending = ref(''), removing = ref(false)
function disarm() { pending.value = '' }
function removalLabel(name: string) {
  return pending.value === name ? `再次点击确认删除「${name}」` : `删除「${name}」`
}
const completed = computed(() => state.value.visible.filter(name => state.value.done.includes(name)).length)
const checked = (name: string) => (editing.value ? state.value.visible : state.value.done).includes(name)
let timer: number
function sync() {
  clearTimeout(timer)
  const now = Date.now()
  timer = window.setTimeout(sync, Math.max(1, Date.parse(dailyPeriod(now).resetAt) - now))
  try { state.value = dailyRecord.read() }
  catch { warning.value = '每日记录读取失败，已暂停写入' }
}
let disposed = false
void dailyRecord.settled().then(() => {
  if (disposed) return
  sync()
  window.addEventListener('focus', sync)
  window.addEventListener('blur', disarm)
  document.addEventListener('visibilitychange', disarm)
  document.addEventListener('visibilitychange', sync)
})
onUnmounted(() => {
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
    await dailyRecord.update(current => removeDaily(current, name))
    ignoreClicksUntil = performance.now() + 450
    warning.value = ''
    if (!disposed) sync()
  } catch { warning.value = '删除失败，请检查本机数据和权限后重试' }
  finally { removing.value = false }
}
async function toggle(name: string) {
  disarm()
  if (removing.value) return
  const edit = editing.value
  try {
    await dailyRecord.update(current => toggleDaily(current, name, edit))
    warning.value = ''
    if (!disposed) sync()
  } catch { warning.value = '每日记录读写失败，请检查本机数据和权限后重试' }
}
async function add() {
  const input = draft.value
  let validation = ''
  try {
    await dailyRecord.update(current => {
      try { return addDaily(current, input) }
      catch (e) { validation = (e as Error).message; throw e }
    })
    if (disposed) return
    sync()
    warning.value = ''
    if (draft.value === input) {
      adding.value = false
      draft.value = ''
    }
    list.value?.scrollTo(0, 0)
  } catch { warning.value = validation || '每日记录读写失败，请检查本机数据和权限后重试' }
}
function toggleForm() {
  disarm()
  adding.value = !adding.value
  warning.value = ''
  if (adding.value) nextTick(() => field.value?.focus())
}
function dismiss() {
  if (pending.value) disarm()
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
      <button :aria-pressed="editing" aria-label="设置展示任务" :title="editing ? '返回每日清单' : '设置展示任务'" @click="disarm(); editing = !editing">
        <svg viewBox="0 0 24 24"><path d="m9.6 2-.5 2.4-2.3 1.3-2.3-.8-2.4 4.2 1.8 1.6v2.6l-1.8 1.6 2.4 4.2 2.3-.8 2.3 1.3.5 2.4h4.8l.5-2.4 2.3-1.3 2.3.8 2.4-4.2-1.8-1.6v-2.6l1.8-1.6-2.4-4.2-2.3.8-2.3-1.3-.5-2.4Z"/><circle cx="12" cy="12" r="3.4"/></svg>
      </button>
      <button aria-label="添加每日任务" :aria-expanded="adding" title="添加每日任务" @click="toggleForm"><svg viewBox="0 0 24 24"><path d="M12 4v16M4 12h16"/></svg></button>
    </div>
    <div role="status" class="announcement">{{ pending ? removalLabel(pending) + '，按 Esc 取消' : '' }}</div>
    <div v-if="editing" class="hint">勾选展示，点两次删除，再点齿轮返回</div>
    <div v-else class="track"><div :style="{ width: 100 * completed / (state.visible.length || 1) + '%' }" /></div>
    <form v-if="adding" @submit.prevent="add">
      <input ref="field" v-model="draft" maxlength="40" placeholder="输入任务名称" aria-label="任务名称" @input="warning = ''" />
      <button class="soft" :disabled="!draft.trim()">添加</button><button type="button" @click="toggleForm">取消</button>
    </form>
    <div v-if="warning" role="alert" class="warning">{{ warning }}</div>
    <div ref="list" class="task-list">
      <div v-for="task in tasks" :key="task" class="task" :class="{ done: !editing && checked(task) }">
        <span>{{ task }}</span>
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
      <p v-if="!tasks.length">{{ editing ? '点加号添加任务，输入同名可恢复已删除的预设。' : '点齿轮选择要展示的任务，或点加号添加。' }}</p>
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
.hint { font-size: 12px; color: var(--blue-ink); }
form { margin-top: 6px; }
input { background: var(--paper-card); padding: 6px 10px; border-radius: 8px; }
.task-list { overflow-y: auto; margin: 8px 0; padding: 0 4px 0 0; }
.task { padding: 5px 6px 5px 10px; border: 1px solid var(--line-soft); background: color-mix(in srgb, var(--paper-card) 74%, transparent); border-radius: 13px; margin-bottom: 7px; font-size: 14px; }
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
