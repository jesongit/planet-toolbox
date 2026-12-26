<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { adoptProfile, backupProfile, mergeMarks, profileUnchanged, readMarks, shareCount, starChanges, uploadBackup, validUid, type Marks, type SyncRestore } from './backup.ts'
import type { LocalProfile, Profile } from './shop-publish.ts'

const props = defineProps<{ marks: Marks; restore: SyncRestore; personal: LocalProfile; visible: boolean; blocked: boolean; warning: string }>()
const count = computed(() => shareCount(props.marks))
const uid = computed(() => props.personal.uid)
const dialog = ref<HTMLDialogElement>()
const busy = ref(false), useProfile = ref(false), message = ref(''), error = ref(false)
defineExpose({ busy })
const preview = ref<Awaited<ReturnType<typeof readMarks>>>()
const total = computed(() => Object.keys(preview.value?.incoming ?? {}).length)
const planned = computed(() => preview.value && total.value ? mergeMarks(props.marks, preview.value.incoming) : undefined)
const stars = computed(() => planned.value && starChanges(props.marks, planned.value))
const disabled = computed(() => busy.value || !props.visible || props.blocked || !validUid(uid.value))
let revision = 0
function invalidate() {
  revision++
  dialog.value?.close()
  preview.value = undefined
  useProfile.value = false
  if (busy.value) message.value = ''
}
watch([() => props.personal, () => props.visible, () => props.blocked], invalidate, { deep: true })
onBeforeUnmount(invalidate)
watch(uid, () => { message.value = '' })
function describe({ nick, starCode }: Profile) {
  return `昵称「${nick || '未填写'}」 · 星空码 ${starCode || '未填写'}`
}
function status(text: string, failed = false) {
  message.value = text
  error.value = failed
}
async function prepare(upload: boolean) {
  if (disabled.value || (upload && props.warning)) return
  const start = revision
  const previous = { ...props.personal }
  busy.value = true
  useProfile.value = false
  preview.value = undefined
  status(upload ? '' : '正在读取备份…')
  try {
    if (!profileUnchanged(previous)) throw Error('个人信息已变化，请重新核对。')
    if (upload) backupProfile(previous)
    else {
      const data = await readMarks(previous.uid)
      if (start !== revision) return
      if (!profileUnchanged(previous)) throw Error('个人信息已变化，请重新核对。')
      preview.value = data
    }
    status('')
    await nextTick()
    if (start === revision && props.visible && dialog.value?.parentElement?.getClientRects().length) dialog.value.showModal()
  } catch (reason) {
    if (start === revision) status(reason instanceof Error ? reason.message : '读取失败，请重试。', true)
  } finally { busy.value = false }
}
async function apply() {
  if (disabled.value || !dialog.value?.open) return
  const start = revision, previous = { ...props.personal }, data = preview.value
  const canCommit = () => start === revision && !props.blocked && profileUnchanged(previous)
  const profile = useProfile.value && data?.profile
  const size = total.value
  dialog.value.close()
  busy.value = true
  let saved = ''
  try {
    if (!canCommit() || (data && data.profile.uid !== previous.uid)) throw Error('个人信息已变化，请重新核对。')
    if (!data) {
      if (props.warning) throw Error(props.warning)
      status('正在上传备份…')
      const marks = props.marks
      const uploaded = await uploadBackup(marks, previous, undefined, () => canCommit() && !props.warning && props.marks === marks)
      if (start === revision) status(`UID ${uploaded} 的备份已上传。`)
      return
    }
    if (planned.value) {
      if (!await props.restore(planned.value, true, canCommit, 'uid-sync')) throw Error('同步未保存，请核对本机记录后重试。')
      if (start !== revision) return
      saved = `UID ${previous.uid} 已合并 ${size} 项。`
    }
    if (profile) adoptProfile(profile, previous)
    status(saved + (profile ? '已采用个人信息。' : ''))
  } catch (reason) {
    if (start === revision) status(saved + (reason instanceof Error ? reason.message : '操作失败，请重试。'), true)
  } finally { busy.value = false }
}
</script>
<template>
  <div class="backup-panel">
    <div class="heading"><strong>{{ validUid(uid) ? `UID ${uid}` : '请在个人信息填写 1–20 位数字 UID' }}</strong><span v-if="validUid(uid)">本机 {{ count }} 项</span></div>
    <div class="actions">
      <button :disabled="disabled || !!warning" @click="prepare(true)">上传备份</button>
      <button :disabled="disabled" @click="prepare(false)">同步备份</button>
    </div>
    <p v-if="message" role="status" :class="{ error }">{{ message }}</p>
    <dialog ref="dialog" aria-labelledby="backup-title">
      <strong id="backup-title">{{ preview ? '同步' : '上传' }}备份 · UID {{ uid }}</strong>
      <template v-if="!preview">
        <p v-if="count">将用本机 {{ count }} 项图鉴和个人信息替换上传范围内的云端备份。保留其他端独有分组和焕彩，作物、花卉、采集只合并。</p>
        <p v-else>本机没有可上传的图鉴，仅替换云端个人信息。</p>
        <p>{{ describe(personal) }}</p>
        <p class="error">知道 UID 的人可读取和更新此备份，内容包括图鉴、UID、昵称和星空码。备份自最近一次上传起保留 30 天。</p>
      </template>
      <template v-else>
        <p>匹配 {{ total }} 项，跳过 {{ preview.skipped }} 项。保留本机记录，重复项取较高等级。</p>
        <p v-if="stars">升星 {{ stars.raised }} 项 · 焕彩 {{ stars.before }} → {{ stars.after }} 项</p>
        <p>云端{{ describe(preview.profile) }}</p>
        <p>本机{{ describe(personal) }}</p>
        <label><input v-model="useProfile" type="checkbox">采用云端昵称和星空码，空值也会覆盖本机资料</label>
      </template>
      <div class="actions"><button autofocus @click="dialog?.close()">取消</button><button :disabled="disabled || (preview ? !total && !useProfile : !!warning)" @click="apply">确认{{ preview ? '同步' : '上传' }}</button></div>
    </dialog>
  </div>
</template>
<style scoped>
.backup-panel { font-size: 13px; padding: 9px 0; }
.heading, .actions { display: flex; align-items: center; gap: 7px; }
.heading { justify-content: space-between; flex-wrap: wrap; }
.heading span, p { color: var(--ink-2); font-size: 12px; }
p { margin-top: 6px; overflow-wrap: anywhere; }
p[role=status] { color: var(--green-dark); font-weight: 600; }
p.error { color: var(--coral-ink); }
.actions { margin-top: 10px; }
button { flex: 1; color: var(--blue-ink); background: var(--blue-soft); }
button:last-child { color: #493c2e; background: var(--yellow); }
label { display: flex; align-items: center; gap: 5px; margin-top: 8px; font-size: 12px; }
label input { flex: none; width: 15px; height: 15px; accent-color: var(--green-dark); }
dialog { max-height: 90vh; overflow: auto; overflow-wrap: anywhere; width: min(310px, 85%); border: 1px solid var(--line-strong); border-radius: 16px; background: var(--paper-card); color: var(--ink); padding: 16px; }
dialog::backdrop { background: #17203370; }
</style>
