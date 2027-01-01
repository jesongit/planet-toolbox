<script setup lang="ts">
import { onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useDiagnostics } from '../diagnostics'
import { useRecording } from '../diagnostic-recording'

const props = defineProps<{ native: boolean; visible: boolean }>()
const { status, ready, saving, opening, readError, actionError, folderMessage, folderFailed, setActive, toggle, open,
  comparing, comparison, compare, compareError, diagnosing, environment, environmentError, diagnose } = useDiagnostics(invoke)
const picker = ref<HTMLInputElement>()
const dialog = ref<HTMLDialogElement>()
const reportLabel = ref<HTMLElement>()
const { recording, minutes, pending, error, feedback, running, uploading, clock, available, act, setVisible, copyId } = useRecording(invoke)
function start() {
  if (!available.value) return
  dialog.value?.close()
  void act('start')
}
function selected(event: Event) {
  const input = event.target as HTMLInputElement
  const files = Array.from(input.files ?? [])
  input.value = ''
  void compare(files)
}
const shown = ref(!document.hidden)
function onVisibilityChange() { shown.value = !document.hidden }
document.addEventListener('visibilitychange', onVisibilityChange)
watch(() => props.native && props.visible && shown.value, active => {
  void setActive(active)
  void setVisible(active)
  if (!active) dialog.value?.close()
}, { immediate: true })
onUnmounted(() => {
  document.removeEventListener('visibilitychange', onVisibilityChange)
  setActive(false)
  setVisible(false)
})
</script>

<template>
  <div class="group diagnostics">
    <div class="row logs">
      <button class="soft record" :disabled="!available" @click="dialog?.showModal()">{{ running ? clock : uploading ? '上传中…' : '录制上传' }}</button>
      <button class="soft" :disabled="diagnosing || comparing" @click="diagnose">{{ diagnosing ? '诊断中…' : '环境诊断' }}</button>
      <button class="soft" :disabled="opening" @click="open">{{ opening ? '正在打开…' : '打开日志目录' }}</button>
    </div>
    <dialog ref="dialog" aria-labelledby="record-title" aria-describedby="record-scope">
      <strong id="record-title">录制上传</strong>
      <div id="record-scope">
        <p>开始后请复现问题。工具箱会临时记录运行步骤、故障原因、耗时和性能，结束时将本次诊断日志和系统、游戏版本等环境信息<strong>自动上传至 ZBot</strong>，供管理员排查。</p>
        <p>不录屏或录音，不上传文件、截图、账号、手账、输入或剪贴板内容。无需开启 Debug，可随时取消录制。</p>
      </div>
      <label class="row">录制时长
        <select v-model.number="minutes">
          <option v-for="n in 10" :key="n" :value="n">{{ n }} 分钟</option>
        </select>
      </label>
      <div class="actions">
        <button class="soft" autofocus @click="dialog?.close()">取消</button>
        <button class="soft submit" :disabled="!available" @click="start">开始录制并自动上传</button>
      </div>
    </dialog>
    <div v-if="running" class="detail">
      <small>录制中 · 到时自动上传{{ recording?.canFinish ? '' : ' · 满 1 分钟可提前结束' }}</small>
      <div class="actions">
        <button class="soft" :disabled="pending || !recording?.remaining" @click="act('cancel')">取消录制</button>
        <button class="soft submit" :disabled="pending || !recording?.canFinish" @click="act('finish')">提前结束并上传</button>
      </div>
    </div>
    <div v-else-if="recording?.reportId" class="receipt" role="status">
      <span>上传成功 · <b ref="reportLabel">{{ recording.reportId }}</b></span>
      <button class="soft" @click="copyId(reportLabel)">复制编号</button>
    </div>
    <template v-else-if="recording?.phase === 'failed'">
      <small class="warning" role="alert">{{ recording.message }}</small>
      <div v-if="recording.retryIn != null" class="actions">
        <button class="soft" :disabled="pending" @click="act('discard')">放弃重试</button>
        <button class="soft submit" :disabled="pending || recording.retryIn > 0" @click="act('retry')">
          {{ recording.retryIn ? recording.retryIn + ' 秒后可重试' : '重新上传' }}
        </button>
      </div>
    </template>
    <small v-if="recording?.truncated" class="warning">已达采集或传输限制，报告仅含部分事件</small>
    <small v-if="feedback" role="status">{{ feedback }}</small>
    <small v-if="error" class="warning" role="alert">{{ error }}</small>
    <small class="files">运行日志 runtime-*.jsonl · 最多 2 份</small>
    <small>本机日志不会上传，录制上传仅发送本次诊断数据</small>
    <small v-if="folderMessage" :class="{warning:folderFailed}" :role="folderFailed ? 'alert' : 'status'">{{ folderMessage }}</small>
    <small v-if="environmentError" class="warning" role="alert">{{ environmentError }}</small>
    <div v-if="environment" class="environment" role="status">
      <strong :class="{warning:environment.failed}">{{ environment.title }}<template v-if="environment.code"> · {{ environment.code }}</template></strong>
      <small v-if="environment.evidence">{{ environment.evidence }}</small>
      <p v-if="environment.detail">{{ environment.detail }}</p>
      <dl>
        <div v-for="[label, value] in environment.rows" :key="label">
          <dt>{{ label }}</dt><dd>{{ value }}</dd>
        </div>
      </dl>
      <input ref="picker" hidden type="file" multiple accept=".jsonl" @change="selected" @cancel="compare([])">
      <button class="soft compare" :disabled="comparing" @click="picker?.click()">{{ comparing ? '正在对照…' : '对照另一台电脑的运行日志' }}</button>
      <small v-if="compareError" class="warning" role="alert">{{ compareError }}</small>
      <div v-if="comparison" class="diff">
        <small>对照诊断时间 {{ comparison.time }}</small>
        <small v-if="!comparison.differences.length">可比较的项目一致</small>
        <template v-else>
          <small>以下差异按本机、对照电脑排列</small>
          <div v-for="[label, here, there] in comparison.differences" :key="label">
            <b>{{ label }}</b>
            <span>{{ here }}</span><span>{{ there }}</span>
          </div>
        </template>
        <small v-if="comparison.unknown.length">缺少数据，无法比较 · {{ comparison.unknown.join('、') }}</small>
      </div>
    </div>
    <div class="row debug">
      <span>Debug 调试日志</span>
      <button role="switch" aria-label="Debug 调试日志" :disabled="!ready || saving" :aria-checked="status.enabled" @click="toggle" />
    </div>
    <small v-if="ready && status.enabled && !readError && (status.cpu != null || status.memory != null)" class="metrics">
      主进程
      <span>CPU {{ status.cpu == null ? '—' : `${status.cpu.toFixed(1)}%` }}</span>
      <span>内存 {{ status.memory == null ? '—' : `${status.memory.toFixed(1)} MiB` }}</span>
    </small>
    <small v-if="readError" class="warning" role="alert">{{ readError }}</small>
    <small v-if="actionError" class="warning" role="alert">{{ actionError }}</small>
    <small v-if="status.error" class="warning" role="alert">{{ status.error }}</small>
  </div>
</template>

<style scoped>
.diagnostics { font-size: 14px; overflow-wrap: anywhere; }
.row, .metrics { display: flex; align-items: center; gap: 8px; }
.row { min-height: 44px; justify-content: space-between; }
.logs { padding: 8px 0 5px; flex-wrap: wrap; }
.logs button { flex: 1 0 auto; padding-inline: 5px; background: var(--blue-soft); color: var(--blue-ink); }
.record { font-variant-numeric: tabular-nums; }
.actions, .receipt { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-bottom: 8px; }
.actions button { flex: 1 0 auto; }
.submit { background: var(--blue-soft); color: var(--blue-ink); }
.receipt { justify-content: space-between; font-size: 13px; color: var(--green-dark); }
.receipt b { user-select: text; }
dialog { width: min(370px, 92%); max-height: 92%; padding: 16px; color: var(--ink); background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 16px; }
dialog::backdrop { background: #17203370; }
dialog p { margin-top: 9px; line-height: 1.65; font-size: 13px; }
dialog p + p { color: var(--ink-2); }
dialog select { padding: 4px 10px; background: var(--paper-bg); border: 1px solid var(--line-strong); }
dialog .actions { margin: 8px 0 0; }
.debug, .environment { border-top: 1px solid var(--line-soft); }
.environment { padding: 8px 0; font-size: 13px; }
.environment small, .files { margin-bottom: 0; }
.environment p { margin-top: 4px; line-height: 1.6; }
dl { margin: 5px 0 0; font-size: 12px; font-variant-numeric: tabular-nums; }
dl div { display: flex; justify-content: space-between; gap: 0 6px; flex-wrap: wrap; }
dt { color: var(--ink-2); }
dd { margin-left: auto; }
small { display: block; font-size: 12px; margin-bottom: 8px; color: var(--ink-2); }
.compare { margin-top: 6px; width: 100%; background: var(--blue-soft); color: var(--blue-ink); }
.diff { margin-top: 8px; }
.diff div { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 2px 8px; padding: 5px 0; border-top: 1px solid var(--line-soft); }
.diff b { grid-column: 1 / -1; font-weight: 600; }
.metrics { flex-wrap: wrap; font-variant-numeric: tabular-nums; }
.warning { color: var(--coral-ink); }
</style>
