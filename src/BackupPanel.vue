<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { adoptProfile, exportCode, importMarks, isShareCode, mergeMarks, readMarks, shareCount, starChanges, type Marks, type ShareRestore } from './backup.ts'
import { labels } from '../offline/lib/journal-backup.ts'
import { readLocalProfile, type LocalProfile, type Profile } from './shop-publish.ts'

const props = defineProps<{ marks: Marks; restore: ShareRestore; personal?: LocalProfile; visible: boolean }>()
const includeProfile = ref(false), useProfile = ref(false)
watch([() => props.personal, () => props.visible], () => { includeProfile.value = useProfile.value = false })
function describe({ nick, starCode, uid }: Profile) {
  return `昵称「${nick || '未填写'}」 · 星空码 ${starCode || '未填写'} · UID ${uid || '未填写'}`
}
const count = computed(() => shareCount(props.marks))
const code = ref(''), message = ref(''), error = ref(false), busy = ref(false)
const field = ref<HTMLElement>(), dialog = ref<HTMLDialogElement>()
const generated = ref(false), selected = ref(false)
type Preview = Awaited<ReturnType<typeof readMarks>> & { mode: '导入' | '合并'; previous?: LocalProfile }
const preview = ref<Preview>()
const total = computed(() => Object.keys(preview.value?.incoming ?? {}).length)
const replacement = computed(() => preview.value?.mode === '导入' && total.value ? importMarks(props.marks, preview.value.incoming, preview.value) : null)
const planned = computed(() => preview.value && total.value ? replacement.value?.next ?? mergeMarks(props.marks, preview.value.incoming) : undefined)
const stars = computed(() => planned.value && starChanges(props.marks, planned.value))
const replacedGroups = computed(() => preview.value?.scope.filter(group => !preview.value?.mergeOnly.includes(group)).map(group => labels[group]).join('、'))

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
      const profile = includeProfile.value ? props.personal : undefined
      includeProfile.value = false
      // 新请求失败时，不能让上一次含名片的分享码仍可点击复制。
      if (generated.value) {
        code.value = ''
        selected.value = generated.value = false
      }
      code.value = await exportCode(props.marks, undefined, profile)
      generated.value = true
      status(profile ? '分享码含个人信息，请仅发给可信的人。' : '已生成分享码，点击六格复制。')
    } else {
      includeProfile.value = false
      const result = await readMarks(code.value)
      const previous = result.profile && readLocalProfile()
      if (!Object.keys(result.incoming).length && !previous) throw Error('没有可用的标记或个人信息，本机记录未更改。')
      useProfile.value = false
      preview.value = { mode, ...result, previous }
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
  const profile = useProfile.value ? data.profile : undefined
  const size = total.value
  if (!size && !profile) return
  dialog.value?.close()
  busy.value = true
  let saved = ''
  try {
    if (planned.value) {
      if (!await props.restore(planned.value, true, undefined, 'share-code')) throw Error('保存失败，请核对本机记录后重试。')
      saved = `已${data.mode} ${size} 项。`
    }
    if (profile) adoptProfile(profile, data.previous)
    edit('')
    status(saved + (profile ? '已采用个人信息。' : ''))
  } catch (reason) {
    status(saved + (reason instanceof Error ? reason.message : '保存失败，请重试。'), true)
  } finally { busy.value = false }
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
      <button :disabled="busy || (!count && !includeProfile)" title="保留生物焕彩" @click="run('导出')">导出</button>
    </div>
    <label><input v-model="includeProfile" type="checkbox" :disabled="busy || !personal">本次导出附带个人信息</label>
    <p v-if="includeProfile && personal" class="error">持码人可查看{{ describe(personal) }}</p>
    <p v-if="message" role="status" :class="{ error }">{{ message }}</p>
    <p>导出会上传至 xbgd.pid.im，持码人可读取</p>
    <dialog ref="dialog" @close="preview = undefined" @keydown.esc.stop>
      <template v-if="preview">
        <strong>确认{{ preview.mode }}{{ total ? ` ${total} 项标记` : '个人信息' }}？</strong>
        <p v-if="preview.skipped">已跳过 {{ preview.skipped }} 项不支持的记录。</p>
        <p v-if="replacement && replacedGroups" class="error">仅替换{{ replacedGroups }}，保留本机生物焕彩。将清除 {{ replacement.removed }} 项。<template v-if="stars && replacement.lowered > stars.lowered">降低 {{ replacement.lowered - stars.lowered }} 项成就档位。</template></p>
        <p v-else-if="total">保留本机记录，重复项取较高等级。</p>
        <p v-if="replacement && replacedGroups && preview.mergeOnly.length">仅合并{{ preview.mergeOnly.map(group => labels[group]).join('、') }}。</p>
        <p v-if="stars" :class="{ error: stars.lowered }">升星 {{ stars.raised }} 项 · 降星 {{ stars.lowered }} 项 · 焕彩 {{ stars.before }} → {{ stars.after }} 项</p>
        <template v-if="preview.profile">
          <p>分享码中的{{ describe(preview.profile) }}</p>
          <p v-if="preview.previous">本机{{ describe(preview.previous) }}</p>
          <p v-else class="error">本机个人信息读取失败，已暂停覆盖。</p>
          <label><input v-model="useProfile" type="checkbox" :disabled="!preview.previous">采用分享码中的个人信息，覆盖本机资料</label>
        </template>
        <div class="actions"><button autofocus @click="dialog?.close()">取消</button><button :disabled="!total && !useProfile" @click="apply">确认{{ preview.mode }}</button></div>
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
label { display: flex; align-items: center; gap: 5px; margin-top: 8px; font-size: 12px; }
label input { flex: none; width: 15px; height: 15px; accent-color: var(--green-dark); }
dialog { max-height: 90vh; overflow: auto; width: min(310px, 85%); border: 1px solid var(--line-strong); border-radius: 16px; background: var(--paper-card); color: var(--ink); padding: 16px; }
dialog::backdrop { background: #17203370; }
dialog .actions { margin-top: 14px; }
</style>
