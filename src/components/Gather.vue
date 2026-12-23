<script setup lang="ts">
import { computed, ref } from 'vue'
import { parseNames, type useExperience } from '../experience'

const props = defineProps<{ experience: ReturnType<typeof useExperience> }>()
const { state, ready, saving, warning, toggle, saveWhitelist } = props.experience
const list = computed(() => state.value.whitelist)
const locked = computed(() => !ready.value || saving.value || !list.value)
const dialog = ref<HTMLDialogElement>()
const enabled = ref(false)
const draft = ref('')
const error = ref('')

function edit() {
  if (!list.value) return
  enabled.value = list.value.enabled
  draft.value = list.value.names.join('\n')
  error.value = ''
  dialog.value?.showModal()
}
async function save() {
  try {
    const names = parseNames(draft.value)
    if (await saveWhitelist({ enabled: enabled.value, names })) dialog.value?.close()
    else error.value = warning.value || '保存未确认，请重试。'
  } catch (e) {
    error.value = (e as Error).message
  }
}
</script>

<template>
  <section aria-label="自动同意采集">
    <h2>自动同意采集</h2>
    <div class="panel">
      <label title="访客登岛时自动同意采集，按 Esc 停止本次操作">自动同意
        <button role="switch" aria-label="自动同意采集" :aria-checked="state.gather" :disabled="locked" @click="toggle('gather')" />
      </label>
      <div class="policy">
        <button class="soft" aria-haspopup="dialog" :disabled="locked" @click="edit">白名单 · {{ list?.names.length ?? '—' }} 人</button>
        <button role="switch" aria-label="采集白名单" :aria-checked="list?.enabled ?? false" :disabled="locked"
          title="开启时只允许名单中的访客，关闭时允许所有访客"
          @click="list && saveWhitelist({ enabled: !list.enabled, names: list.names })" />
      </div>
    </div>
    <dialog ref="dialog" aria-labelledby="gather-title" @cancel="saving && $event.preventDefault()">
      <form @submit.prevent="save">
        <h3 id="gather-title">采集白名单</h3>
        <label>启用白名单
          <button type="button" role="switch" aria-label="启用白名单" :aria-checked="enabled" :disabled="saving" @click="enabled = !enabled" />
        </label>
        <p>{{ !enabled ? '自动同意开启时，允许所有访客采集。' : draft.trim() ? '仅允许开关左侧昵称与名单一致的访客采集。' : '名单为空，不会自动允许任何访客采集。' }}</p>
        <textarea v-model="draft" aria-label="访客昵称" placeholder="每行一个完整昵称，重复项自动合并" autofocus
          spellcheck="false" :disabled="saving" @input="error = ''" />
        <p v-if="error" class="warning" role="alert">{{ error }}</p>
        <div class="actions">
          <button type="button" class="soft" :disabled="saving" @click="dialog?.close()">取消</button>
          <button type="submit" class="save" :disabled="locked">保存</button>
        </div>
      </form>
    </dialog>
  </section>
</template>

<style scoped>
h2 { font-size: 13px; margin: 8px 5px 4px; color: var(--ink-2); }
.panel, label, .policy, .actions { display: flex; align-items: center; gap: 8px; justify-content: space-between; }
.panel { padding: 8px 12px; color: var(--ink-2); font-size: 12px; background: color-mix(in srgb, var(--paper-card) 90%, transparent); border: 1px solid var(--line-strong); border-radius: 16px; }
label { cursor: pointer; white-space: nowrap; }
.policy .soft { color: var(--blue-ink); font-size: 12px; font-variant-numeric: tabular-nums; }
button[role=switch] { flex: none; min-height: 20px; width: 36px; padding: 3px; background: var(--line-strong); }
button[aria-checked=true] { background: var(--blue-book); }
button[role=switch]::after { content: ''; display: block; background: white; border-radius: 50%; width: 14px; height: 14px; }
button[aria-checked=true]::after { transform: translateX(16px); }
dialog { width: min(360px, 92%); max-height: 92%; padding: 16px; color: var(--ink); background: var(--paper-bg); border: 1px solid var(--line-strong); border-radius: 18px; box-shadow: var(--shadow-hover); }
dialog::backdrop { background: #17233770; }
form { display: grid; gap: 10px; }
h3 { font-size: 16px; margin: 0; }
p { color: var(--ink-2); font-size: 12px; overflow-wrap: anywhere; }
textarea { width: 100%; height: clamp(85px, 30vh, 220px); resize: none; padding: 9px; border: 1px solid var(--line-strong); border-radius: 10px; background: var(--paper-card); line-height: 1.8; }
.actions button { flex: 1; min-height: 34px; }
.save { background: var(--yellow); color: #493c2e; }
.save:hover:enabled { background: var(--yellow-hover); color: #493c2e; }
</style>
