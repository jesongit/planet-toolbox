<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { items, search, type Item } from '../model'
import type { AccountTools } from '../records'
import type { Marks } from '../backup'
import { journalTrace } from '../journal-actions'
import { enhancedNotices } from '../enhanced-notice'
import { missingCreatures, selectedNeedNames, needIssue, needLabels, needReceipt, type NeedRank, type NeedReceipt } from '../creature-needs'
import { bindMessage } from './journalAccounts'
import ItemIcon from './ItemIcon.vue'
import ItemSummary from './ItemSummary.vue'

const props = defineProps<{account?:AccountTools; marks:Marks; resetting:boolean; warning?:string}>()
const emit = defineEmits<{ rejected:[uid:string, reason:string] }>()
const notices = enhancedNotices(args => invoke('enhanced_notice', args))
const dialog = ref<HTMLDialogElement>(), checking = ref(false), sending = ref(false), status = ref('')
type Draft = { account:AccountTools; marks:Marks; cards:Item[]; label:string; log:ReturnType<typeof journalTrace> }
const draft = shallowRef<Draft>()
const query = ref(''), selected = ref(new Set<string>())
const visible = computed(() => {
  const cards = draft.value?.cards ?? []
  if (!query.value.trim()) return cards
  const keys = new Set(cards.map(item => item.key))
  return search(query.value).filter(item => keys.has(item.key))
})
function chooseAll() {
  selected.value = new Set(draft.value?.cards.map(item => item.name))
}

function feedback(log: Draft['log'], message:string, progress = false) {
  status.value = message
  notices.show(log, 'needs', message, progress)
}
async function prepare(rank:NeedRank) {
  if (checking.value || sending.value || draft.value || props.resetting) return
  const log = journalTrace(), label = needLabels[rank]
  log(rank === 3 ? 'enhanced_need_gold' : 'enhanced_need_purple')
  const {account, marks} = props
  if (!account) {
    log('enhanced_need_blocked')
    return feedback(log, props.warning || bindMessage)
  }
  if (!/^\d{9}$/.test(account.uid) || account.uid === '000000000') {
    log('enhanced_need_uid')
    return feedback(log, needIssue('uid').message)
  }
  checking.value = true
  log('enhanced_need_binding')
  try {
    const bound = await invoke<boolean>('enhanced_qq_bound_need', {uid:account.uid})
    if (props.account !== account || props.marks !== marks || props.resetting) {
      log('enhanced_need_stale')
      return feedback(log, '手账已变化，请重新登记')
    }
    if (bound !== true) throw 'unbound'
  } catch (error) {
    const {code,message} = needIssue(error)
    log(`enhanced_need_${code}`)
    if (props.account === account) feedback(log, message)
    return
  } finally { checking.value = false }
  const cards = missingCreatures(items, marks, rank)
  if (!cards.length) {
    log('enhanced_need_empty')
    return feedback(log, '没有未解锁的' + label + '生物')
  }
  const request = {account,marks,cards,label,log}
  draft.value = request
  chooseAll()
  log('enhanced_need_preview')
  feedback(log, label + '图鉴 · ' + cards.length + ' 种待确认')
  await nextTick()
  if (draft.value === request) dialog.value?.showModal()
}
function close() {
  draft.value = undefined
  selected.value.clear()
  query.value = ''
  dialog.value?.close()
}
function cancel(stale = false) {
  const request = draft.value
  if (!request || sending.value) return
  close()
  request.log(stale ? 'enhanced_need_stale' : 'enhanced_need_cancelled')
  feedback(request.log, stale ? '手账已变化，请重新登记' : '已取消登记')
}
watch([() => props.account, () => props.marks, () => props.resetting], () => {
  status.value = ''
  cancel(true)
}, {flush:'sync'})
async function submit() {
  const request = draft.value
  if (!request || sending.value) return
  const { account, marks, cards, log, label } = request
  const current = () => props.account === account && props.marks === marks && !props.resetting
  if (!current()) return cancel(true)
  const names = selectedNeedNames(cards, selected.value)
  if (!names.length) return
  log(names.length === cards.length ? 'enhanced_need_all' : 'enhanced_need_subset')
  sending.value = true
  try {
    if (account.verifyPlayer && (!await account.verifyPlayer().catch(() => false) || !current())) {
      log('enhanced_need_stale')
      return feedback(log, '当前手账未确认，请重新登记')
    }
    log('enhanced_need_post')
    feedback(log, '正在登记' + label + '图鉴 · ' + names.length + ' 种', true)
    const reply = await invoke<NeedReceipt>('enhanced_qq_need', {uid:account.uid,names})
    const message = needReceipt(reply, names.length)
    log(reply.invalid === names.length ? 'enhanced_need_unmatched' : reply.invalid ? 'enhanced_need_partial'
      : reply.added ? 'enhanced_need_saved' : 'enhanced_need_existing')
    if (reply.confirmation !== 'none') log(reply.confirmation === 'unknown' ? 'enhanced_need_unknown_delivery'
      : reply.confirmation === 'failed' ? 'enhanced_need_failed' : 'enhanced_need_sent')
    feedback(log, (props.account !== account ? '原手账 · ' : '') + label + '图鉴 · ' + message)
  } catch (error) {
    const {code,message} = needIssue(error)
    log(`enhanced_need_${code}`)
    if (code === 'invalid_binding' || code === 'tracking_refresh') emit('rejected',account.uid,code)
    feedback(log,message)
  } finally {
    sending.value = false
    close()
  }
}
</script>

<template>
  <section aria-label="图鉴登记">
    <h2>图鉴登记</h2>
    <div class="card">
      <div class="buttons">
        <button class="soft" :disabled="checking || sending || resetting" @click="prepare(3)">登记金色图鉴</button>
        <button class="soft" :disabled="checking || sending || resetting" @click="prepare(2)">登记紫色图鉴</button>
      </div>
      <p v-if="status" role="status">{{ status }}</p>
    </div>
    <dialog ref="dialog" aria-labelledby="need-title" @cancel.prevent="cancel()">
      <template v-if="draft">
        <div class="heading">
          <strong id="need-title">登记{{ draft.label }}图鉴</strong>
          <span aria-live="polite">已选 {{ selected.size }} / {{ draft.cards.length }}</span>
        </div>
        <small>UID {{ draft.account.uid }} · 新增登记将在绑定的 QQ 群确认</small>
        <div class="picker-tools">
          <input type="search" v-model="query" aria-label="搜索生物" placeholder="搜索生物、地区…" :disabled="sending" />
          <button class="soft" :disabled="sending || selected.size === draft.cards.length" @click="chooseAll">全选</button>
          <button class="soft" :disabled="sending || !selected.size" @click="selected.clear()">清空</button>
        </div>
        <div class="results" role="group" aria-label="未解锁生物" :key="query">
          <article v-for="item in visible" :key="item.key">
            <label class="row-head">
              <span class="entry">
                <ItemIcon :item="item" />
                <ItemSummary :item="item" />
              </span>
              <input type="checkbox" v-model="selected" :value="item.name" :aria-label="item.name" :disabled="sending" />
            </label>
          </article>
          <p v-if="!visible.length" class="no-results">没有匹配的未解锁生物</p>
        </div>
        <small>有效期 3 天，已登记的不续期，过期后需手动重登。</small>
        <div class="buttons">
          <button autofocus class="soft" :disabled="sending" @click="cancel()">取消</button>
          <button class="action" :disabled="sending || !selected.size" @click="submit">{{ sending ? '登记中…' : '确认登记' }}</button>
        </div>
      </template>
    </dialog>
  </section>
</template>

<style scoped>
h2 { font-size:13px; color:var(--ink-2); margin:5px 5px 4px }
.card, dialog { border:1px solid var(--line-strong); border-radius:16px; background:var(--paper-card); padding:10px 14px; color:var(--ink); font-size:13px }
.buttons { display:grid; grid-template-columns:1fr 1fr; gap:6px }
button { min-height:34px }
.action { background:var(--yellow); color:#493c2e }
p { margin:7px 0 0; line-height:1.5; overflow-wrap:anywhere; white-space:pre-line }
dialog { width:min(480px,calc(100vw - 20px)); height:min(700px,calc(100dvh - 24px)); max-width:100%; max-height:100%; padding:12px }
dialog[open] { display:flex; flex-direction:column; gap:8px }
dialog::backdrop { background:#17203370 }
.heading, .picker-tools { display:flex; align-items:center; gap:6px }
.heading { justify-content:space-between; font-size:16px }
.heading span { font-size:13px; font-weight:700; font-variant-numeric:tabular-nums; color:var(--blue-ink); background:var(--blue-soft); padding:3px 9px; border-radius:var(--radius-pill) }
.picker-tools input { flex:1; height:34px; padding:0 12px; border-radius:var(--radius-pill); background:var(--paper-soft); border:1px solid var(--line-strong) }
.results { min-height:70px; margin-right:-6px }
article { margin-bottom:5px }
article:has(input:checked) { border-color:var(--line-strong); background:var(--paper-soft) }
.row-head, input[type=checkbox] { cursor:pointer }
.row-head { border-radius:inherit }
.row-head:hover { background:var(--paper-warm) }
input[type=checkbox] { width:18px; height:18px; flex:none; margin:0 2px; accent-color:var(--green) }
.entry :deep(.copy strong) { white-space:normal; overflow-wrap:anywhere }
.no-results { text-align:center; color:var(--ink-2) }
@media (max-height:450px) {
  dialog[open] { padding:9px 11px; gap:5px }
}
</style>
