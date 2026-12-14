<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { exportCode, importMarks, isShareCode, mergeMarks, readMarks, shareCount, type Marks } from './backup.ts'

const props = defineProps<{ marks: Marks; restore: (marks: Marks, silent?: boolean) => Promise<boolean> }>()
const count = computed(() => shareCount(props.marks))
const code = ref(''), message = ref(''), error = ref(false), busy = ref(false)
const field = ref<HTMLElement>(), dialog = ref<HTMLDialogElement>()
const generated = ref(false), selected = ref(false)
const preview = ref<{ mode: '导入' | '合并'; incoming: Marks; skipped: number }>()
const replacement = computed(() => preview.value?.mode === '导入' ? importMarks(props.marks, preview.value.incoming) : null)

function status(text: string, failed = false) {
  message.value = text
  error.value = failed
}
function edit(value: string) {
  code.value = value
  selected.value = generated.value = false
  status('')
}
function paste(event: ClipboardEvent) {
  if (busy.value) return
  const value = event.clipboardData?.getData('text/plain').trim()
  if (isShareCode(value)) edit(value)
  else status('请粘贴六位分享码，区分大小写。', true)
}
async function copy() {
  if (!isShareCode(code.value)) return
  try {
    await navigator.clipboard.writeText(code.value)
    status('分享码已复制')
  } catch {
    field.value?.focus()
    selected.value = true
    status('请按 Ctrl+C 复制分享码。', true)
  }
}
function keydown(e: KeyboardEvent) {
  if (busy.value || e.isComposing || e.altKey) return
  if (e.ctrlKey || e.metaKey) {
    if (e.key.toLowerCase() === 'a') { e.preventDefault(); selected.value = true }
    return
  }
  if (e.key === 'Backspace' || e.key === 'Delete') {
    e.preventDefault()
    edit(selected.value || e.key === 'Delete' ? '' : code.value.slice(0, -1))
  } else if (/^[a-zA-Z0-9_-]$/.test(e.key)) {
    e.preventDefault()
    if (selected.value || generated.value) edit(e.key)
    else if (code.value.length < 6) edit(code.value + e.key)
  }
}
async function run(mode: '导入' | '合并' | '导出') {
  if (busy.value) return
  busy.value = true
  status(mode === '导出' ? '正在生成分享码…' : '正在读取分享码…')
  try {
    if (mode === '导出') {
      code.value = await exportCode(props.marks)
      generated.value = true
      status('已生成分享码，点击六格复制。')
    } else {
      const result = await readMarks(code.value)
      if (!Object.keys(result.incoming).length) throw Error('没有可用的标记，本机记录未更改。')
      preview.value = { mode, ...result }
      status('')
      await nextTick()
      // 网络请求期间可能已切到其他页，隐藏的模态框会拦截整窗操作。
      if (field.value?.getClientRects().length) dialog.value?.showModal()
      else {
        preview.value = undefined
        status('已取消预览，请重新选择导入或合并。')
      }
    }
  } catch (reason) {
    status(reason instanceof Error ? reason.message : '请求失败，请重试。', true)
  } finally { busy.value = false }
}
async function apply() {
  const data = preview.value
  if (!data || busy.value) return
  const next = replacement.value?.next ?? mergeMarks(props.marks, data.incoming)
  dialog.value?.close()
  busy.value = true
  const saved = await props.restore(next, true)
  busy.value = false
  if (!saved) return status('保存失败，请核对本机记录后重试。', true)
  edit('')
  status(`已${data.mode} ${Object.keys(data.incoming).length} 项`)
}
</script>
<template>
  <div class="backup-panel">
    <div class="heading"><strong>六位分享码</strong><span>区分大小写 · 可导出 {{ count }} 项</span></div>
    <div ref="field" class="cells" :class="{ selected, generated }" tabindex="0" role="textbox" aria-label="六位分享码，区分大小写，可直接粘贴" :aria-readonly="busy"
      :title="generated ? '点击复制分享码' : '直接键入或按 Ctrl+V 粘贴，区分大小写'"
      @click="generated && copy()" @blur="selected = false" @keydown="keydown" @paste.prevent="paste"
      @copy.prevent="$event.clipboardData?.setData('text/plain', code)">
      <span v-for="n in 6" :key="n" :class="{ current: n === code.length + 1 }">{{ code[n - 1] }}</span>
    </div>
    <div class="actions">
      <button :disabled="busy || !isShareCode(code)" @click="run('导入')">导入</button>
      <button :disabled="busy || !isShareCode(code)" @click="run('合并')">合并</button>
      <button :disabled="busy || !count" @click="run('导出')">导出</button>
    </div>
    <p v-if="message" role="status" :class="{ error }">{{ message }}</p>
    <p>导入覆盖可分享标记，合并保留较高星级。<br>本机保留生物焕彩，网页分享按三星。<br>导出会上传至 xbgd.pid.im，持码人可读取。</p>
    <dialog ref="dialog" @close="preview = undefined" @keydown.esc.stop>
      <template v-if="preview">
        <strong>确认{{ preview.mode }} {{ Object.keys(preview.incoming).length }} 项？</strong>
        <p v-if="preview.skipped">已跳过 {{ preview.skipped }} 项不支持的记录。</p>
        <p v-if="replacement" class="error">保留本机生物焕彩，替换其余可分享标记。将清除 {{ replacement.removed }} 项，降低 {{ replacement.lowered }} 项星级。</p>
        <p v-else>保留本机记录，重复项取较高星级。</p>
        <div class="actions"><button autofocus @click="dialog?.close()">取消</button><button @click="apply">确认{{ preview.mode }}</button></div>
      </template>
    </dialog>
  </div>
</template>
<style scoped>
.backup-panel { font-size: 13px; padding: 9px 0; }
.heading, .actions, .cells { display: flex; align-items: center; gap: 7px; }
.heading { justify-content: space-between; }
.heading span, p { color: var(--ink-2); font-size: 12px; }
p { margin-top: 6px; overflow-wrap: anywhere; }
p[role=status] { color: var(--green-dark); font-weight: 600; }
p.error { color: var(--coral-ink); }
.cells { margin: 9px auto; justify-content: center; cursor: text; outline: none; }
.cells span { flex: 1; max-width: 46px; height: 39px; background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 10px; display: grid; place-items: center; font: bold 21px Consolas, monospace; }
.cells:focus span { border-color: var(--blue-book); }
.cells:focus .current { box-shadow: inset 0 0 0 2px var(--yellow); }
.selected span, .generated:hover span { background: var(--blue-soft); }
.generated { cursor: copy; }
button { flex: 1; color: var(--blue-ink); background: var(--blue-soft); }
button:last-child { color: #493c2e; background: var(--yellow); }
dialog { width: min(310px, 85%); border: 1px solid var(--line-strong); border-radius: 16px; background: var(--paper-card); color: var(--ink); padding: 16px; }
dialog::backdrop { background: #17203370; }
dialog .actions { margin-top: 14px; }
</style>
