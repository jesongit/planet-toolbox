<script setup lang="ts">
import { computed, ref, shallowRef, watch } from 'vue'
import { journalTrace } from '../journal-actions'
import type { enhancedNotices } from '../enhanced-notice'
import { readUploads, uploadLabels, uploadReason, uploadStatus, uploadTime, type UploadRecord } from '../upload-history'

const props = defineProps<{ uid:string; revision:number; show:ReturnType<typeof enhancedNotices>['show'] }>()
const dialog = ref<HTMLDialogElement>()
const records = shallowRef<UploadRecord[]>([])
const error = ref(false), query = ref(''), channel = ref('')
const matches = computed(() => {
  const term = query.value.trim().toLowerCase()
  return records.value.map(record => {
    const parts = record.parts.filter(p => !channel.value || channel.value === p.channel)
      .map(p => ({ ...p, rows:term ? p.rows.filter(row => row.name.toLowerCase().includes(term)) : p.rows }))
      .filter(p => p.rows.length)
    const statuses = new Set(parts.map(p => uploadStatus(p.result)))
    const summary = statuses.size === 1 ? [...statuses][0] : statuses.has('已确认') ? '部分确认' : '未确认'
    return { ...record, parts, summary }
  }).filter(record => record.parts.length)
})
function load() {
  try { records.value = readUploads(props.uid); error.value = false }
  catch { records.value = []; error.value = true }
}
function open() {
  if (!props.uid) return
  const log = journalTrace()
  log('enhanced_history_open')
  query.value = channel.value = ''
  load()
  dialog.value?.showModal()
  const count = records.value.length
  log(error.value ? 'enhanced_history_read_failed' : count ? 'enhanced_history_loaded' : 'enhanced_history_empty')
  props.show(log, 'market', error.value ? '上传记录读取失败' : count ? '上传记录 · 最近 ' + count + ' 次' : '暂无上传记录')
}
watch(() => props.revision, () => { if (dialog.value?.open) load() })
</script>

<template>
  <button class="soft history" :disabled="!uid" @click="open">上传记录</button>
  <dialog ref="dialog" aria-labelledby="upload-title" @close="records = []">
    <div class="title">
      <strong id="upload-title">自动上传记录</strong>
      <button class="soft" autofocus @click="dialog?.close()">关闭</button>
    </div>
    <p v-if="error" role="alert">读取上传记录失败，原记录已保留。</p>
    <p v-else-if="!records.length" role="status">当前账号暂无上传记录</p>
    <template v-else>
      <div class="filters">
        <input v-model="query" type="search" placeholder="搜索物品名" aria-label="搜索物品名" />
        <select v-model="channel" aria-label="上传类型">
          <option value="">全部类型</option>
          <option v-for="(label,key) in uploadLabels" :key="key" :value="key">{{ label }}</option>
        </select>
      </div>
      <small>当前账号 · 本机最近 {{ records.length }} 次 · 北京时间</small>
      <div class="list" tabindex="0">
        <p v-if="!matches.length" role="status">没有匹配的记录</p>
        <details v-for="record in matches" :key="record.at">
          <summary>
            <span class="result" :class="{ ok:record.summary === '已确认' }">{{ record.summary }}</span>
            <time>{{ uploadTime(record.at) }}</time> · {{ record.visiting ? '拜访' : '本岛' }}
            <bdi v-if="record.owner">{{ record.owner.nick }}</bdi>
          </summary>
          <div v-if="record.owner" class="owner">
            <span>UID <b>{{ record.owner.uid }}</b></span>
            <span v-if="record.owner.starCode">星空码 <b>{{ record.owner.starCode }}</b></span>
          </div>
          <div v-for="(part,i) in record.parts" :key="i" class="part">
            <div class="item">
              <b>{{ uploadLabels[part.channel] }} · {{ part.rows.length }} 项</b>
              <span class="result" :class="{ ok:part.result === 'confirmed' }">{{ uploadStatus(part.result) }}</span>
            </div>
            <p v-if="uploadReason(part.result)" class="result">{{ uploadReason(part.result) }}</p>
            <div v-for="(item,j) in part.rows" :key="j" class="item">
              <span>{{ item.name }}{{ item.shiny ? ' · 焕彩' : '' }}{{ item.quantity ? ' × ' + item.quantity : '' }}</span>
              <span v-if="item.price" class="price">
                {{ item.quantity ? '单价' : '' }}<img src="/brand/coin.webp" alt="碎钱" />{{ item.price }}
              </span>
            </div>
          </div>
        </details>
      </div>
    </template>
  </dialog>
</template>

<style scoped>
.history { flex:1 }
dialog { width:min(400px,92%); max-height:90%; padding:12px 14px; color:var(--ink); font-size:13px; background:var(--paper-card); border:1px solid var(--line-strong); border-radius:16px; overflow-wrap:anywhere }
dialog[open] { display:flex; flex-direction:column; gap:8px }
dialog::backdrop { background:#17203370 }
.title,.filters,.item { display:flex; align-items:center; justify-content:space-between; gap:8px }
.item { padding:3px 0 }
.item + .item { border-top:1px solid var(--line-soft) }
strong { font-size:16px }
input,select { min-height:32px; padding:4px 9px; border-radius:9px; border:1px solid var(--line-strong); background:var(--paper-card) }
input { flex:1; min-width:0 }
.list { overflow:auto; font-variant-numeric:tabular-nums; border-top:1px solid var(--line-strong) }
details { border-bottom:1px solid var(--line-soft) }
summary { padding:9px 0; color:var(--ink-2); font-size:12px; font-weight:700; cursor:pointer; line-height:1.6 }
summary .result { float:right; margin-left:6px }
time,.owner span { white-space:nowrap }
bdi { color:var(--ink); font-size:13px }
.owner { display:flex; flex-wrap:wrap; gap:4px 14px; margin:0 0 8px 9px; color:var(--ink-2); font-size:12px; user-select:text }
.owner b { color:var(--ink) }
.part { background:var(--paper-warm); padding:6px 9px; margin-bottom:7px; border-radius:10px; line-height:1.8 }
.result,[role=alert] { color:var(--coral-ink) }
.result { font-size:12px }
.ok,.price { color:var(--green-dark) }
.price { display:flex; align-items:center; flex:none; gap:3px }
.price img { width:15px; height:15px }
</style>
