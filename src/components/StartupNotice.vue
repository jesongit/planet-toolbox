<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { version } from '../../package.json'
import changelog from '../../CHANGELOG.md?raw'
import { backgroundKeys, foregroundKeys, screenshotWarning, cookingWarning, seenVersionKey, startupNotice } from '../startup'

defineProps<{ screenshotReady: boolean; cookingReady: boolean }>()
const dialog = ref<HTMLDialogElement>()
const welcome = ref(false)
const groups = [
  { title: '工具箱收起或在后台', keys: backgroundKeys },
  { title: '工具箱在前台', keys: foregroundKeys },
]
const notes = changelog.split(/\r?\n## /)[0].split(/\r?\n/).slice(1).map(line => line.replace(/^- /, '').trim()).filter(Boolean)
onMounted(() => {
  let previous: string | null
  try { previous = localStorage.getItem(seenVersionKey) } catch { return }
  const notice = startupNotice(previous, version)
  if (!notice) return
  welcome.value = notice === 'welcome'
  dialog.value?.showModal()
})
function acknowledge() {
  try { localStorage.setItem(seenVersionKey, version) } catch { /* 存储不可用时仍允许关闭 */ }
}
</script>
<template>
  <dialog ref="dialog" aria-labelledby="notice-title" @close="acknowledge">
    <div class="title"><img src="/brand/hyg-favicon-48.webp" alt="" width="32" height="32" />
      <h2 id="notice-title">{{ welcome ? '工具箱快捷键' : `已更新至 v${version}` }}</h2>
    </div>
    <div class="content" tabindex="0">
      <template v-if="welcome">
        <section v-for="group in groups" :key="group.title">
          <h3>{{ group.title }}</h3>
          <div v-for="[key, text, detail] in group.keys" :key="key" class="key">
            <kbd>{{ key }}</kbd><span>{{ text }}<small v-if="detail">{{ detail }}</small></span>
          </div>
          <p v-if="group.keys === backgroundKeys && !cookingReady" class="warning" role="alert">{{ cookingWarning }}</p>
          <p v-if="group.keys === backgroundKeys && !screenshotReady" class="warning" role="alert">{{ screenshotWarning }}</p>
        </section>
      </template>
      <ul v-else><li v-for="line in notes" :key="line">{{ line }}</li></ul>
    </div>
    <button autofocus @click="dialog?.close()">知道了</button>
  </dialog>
</template>
<style scoped>
dialog { width: min(370px, 92%); max-height: 92%; padding: 16px; color: var(--ink); background: var(--paper-bg); border: 1px solid var(--line-strong); border-radius: 18px; box-shadow: var(--shadow-hover); }
dialog[open] { display: flex; flex-direction: column; gap: 12px; }
dialog::backdrop { background: #17233770; }
.title, .key { display: flex; align-items: center; gap: 9px; }
h2 { font-size: 18px; }
.content { overflow: auto; font-size: 13px; overscroll-behavior: contain; }
h3 { color: var(--blue-ink); font-size: 13px; margin: 0 0 5px; }
section + section { margin-top: 12px; }
.key { justify-content: space-between; padding: 5px 0; text-align: right; }
.key small { display: block; color: var(--ink-2); font-size: 11px; }
.key + .key { border-top: 1px solid var(--line-soft); }
kbd { font-size: 12px; }
ul { margin: 0; padding-left: 20px; line-height: 1.7; }
li + li { margin-top: 7px; }
button { flex: none; min-height: 35px; background: var(--yellow); color: #493c2e; }
</style>
