<script setup lang="ts">
import { ref } from 'vue'
import BackupPanel from '../BackupPanel.vue'
import DiagnosticsSettings from './DiagnosticsSettings.vue'
import { update, checkUpdate, installUpdate, toggleAutomatic } from '../updates'
import changelog from '../../CHANGELOG.md?raw'
import cookingLicense from '../../offline/maapetit/v0.2.6-beta.3/LICENSE?raw'
const mib = (bytes: number) => (bytes / 1048576).toFixed(1) + ' MiB'
import type { Marks } from '../backup'
import { scopes } from '../catalog-core'
import StorageSettings from './StorageSettings.vue'
import type { Preferences } from '../preferences'

defineProps<{ visible: boolean; hotkey: boolean; cookingReady: boolean; captureReady: boolean; screenshotReady: boolean; lastCapture: string; marks: Marks; restore: (marks: Marks, silent?: boolean) => Promise<boolean>; warning: string; native: boolean; pinned: boolean; busy: boolean; night: boolean; status: string; refreshing: boolean }>()
const showVersion = ref(false)
const prefs = defineModel<Preferences>({ required: true })
const opacity = defineModel<number>('opacity', { required: true })
defineEmits(['pin', 'theme', 'saveOpacity', 'refresh'])
import { backgroundKeys, foregroundKeys, screenshotWarning, cookingWarning } from '../startup'
</script>
<template>
  <section class="settings" aria-label="工具箱设置">
    <h2>界面显示</h2>
    <div class="group">
      <div class="pref">主题<div class="pair">
        <button :aria-pressed="!night" @click="night && $emit('theme')">日间</button>
        <button :aria-pressed="night" @click="!night && $emit('theme')">夜间</button>
      </div></div>
      <label class="pref">背景不透明度<span class="slider"><input v-model.number="opacity" aria-label="设置背景不透明度" type="range" min="30" max="100" @change="$emit('saveOpacity')" />{{ opacity }}%</span></label>
      <div v-if="native" class="pref">窗口置顶<button role="switch" aria-label="窗口置顶" :disabled="busy" :aria-checked="pinned" @click="$emit('pin')" /></div>
    </div>
    <h2>速查</h2>
    <div class="group">
      <label class="pref">启动搜索范围<select v-model="prefs.startup" aria-label="启动搜索范围">
        <option v-for="(name,id) in scopes" :key="id" :value="id">{{ name }}</option>
      </select></label>
      <div class="pref">显示最近查看<button role="switch" aria-label="显示最近查看" :aria-checked="prefs.showRecent" @click="prefs.showRecent = !prefs.showRecent" /></div>
    </div>
    <h2>市场</h2>
    <div class="group">
      <label class="pref">自动刷新<select v-model.number="prefs.minutes" aria-label="自动刷新">
        <option v-for="n in [5,10,15]" :key="n" :value="n">每 {{ n }} 分钟</option>
      </select></label>
      <div class="pref"><small role="status">{{ status || '等待更新' }}</small><button class="refresh" :disabled="refreshing" @click="$emit('refresh')">{{ refreshing ? '刷新中…' : '↻ 立即刷新' }}</button></div>
    </div>
    <h2>导入导出</h2>
    <div class="group">
      <div v-if="warning" class="warning" role="alert">{{ warning }}</div>
      <BackupPanel :marks="marks" :restore="restore" />
    </div>
    <template v-if="native">
      <h2>版本与更新</h2>
      <div class="group updates">
        <div class="pref update-header">
          <span>星笺工具箱 <button class="version" title="更新记录与第三方许可" :aria-label="`v${update.version} 更新记录与第三方许可`" :aria-expanded="showVersion" @click="showVersion = !showVersion">v{{ update.version }}</button></span>
          <div class="update-actions">
            <button v-if="update.release?.available" class="refresh install" :disabled="update.checking || update.installing" @click="installUpdate">{{ update.installing ? '更新中…' : '更新并重启' }}</button>
            <button class="refresh" :disabled="update.checking || update.installing" @click="checkUpdate()">{{ update.checking ? '检查中…' : '检查更新' }}</button>
          </div>
        </div>
        <small v-if="update.installError" class="warning" role="alert" @vue:mounted="$event.el?.scrollIntoView({ block: 'nearest' })">更新未完成。{{ update.installError }}</small>
        <small v-if="update.recovery" class="warning" role="alert">{{ update.recovery }}</small>
        <small v-if="update.status" role="status">{{ update.status }}</small>
        <template v-if="update.progress?.phase === 'downloading'">
          <progress aria-label="更新下载进度" :value="update.progress.downloaded" :max="update.progress.total || 1" />
          <small>{{ mib(update.progress.downloaded) }} / {{ mib(update.progress.total) }}</small>
        </template>
        <div v-if="showVersion" class="version-info">
          <p class="capture-result" tabindex="0" aria-label="更新记录">{{ changelog }}</p>
          <small>烹饪模板来自 MaaPetit v0.2.6-beta.3，采用 AGPL-3.0 许可。</small>
          <pre tabindex="0" aria-label="识别模板许可全文">{{ cookingLicense }}</pre>
        </div>
        <div class="pref">后台自动检查<button role="switch" aria-label="后台自动检查更新" :aria-checked="update.automatic" @click="toggleAutomatic" /></div>
        <template v-if="update.release?.available">
          <small>更新包 {{ mib(update.release.size) }}。更新前会备份本机数据，重启后点击托盘图标打开。</small>
          <p class="capture-result">{{ update.release.notes }}</p>
        </template>
        <small v-if="update.checked">上次检查 {{ update.checked }}</small>
      </div>
      <h2>本机存储</h2>
      <StorageSettings :visible="visible" :installing="update.installing" />
      <h2>诊断</h2>
      <DiagnosticsSettings :native="native" :visible="visible" />
    </template>
    <h2>快捷键 · 工具箱收起或在后台</h2>
    <div class="group">
      <div v-for="[key, text, detail] in backgroundKeys" :key="key" class="pref shortcut">
        <kbd>{{ key }}</kbd><span>{{ text }}<small v-if="detail">{{ detail }}</small></span>
      </div>
      <div v-if="native && !screenshotReady" class="warning" role="alert">{{ screenshotWarning }}</div>
      <div v-if="native && !hotkey" class="warning" role="alert">Alt+Q 不可用，请从托盘打开工具箱，解除快捷键占用后重启。</div>
      <div v-if="native && !cookingReady" class="warning" role="alert">{{ cookingWarning }}</div>
      <div v-if="native && !captureReady" class="warning" role="alert">Alt+W 已被占用，请调整后重启工具箱。</div>
      <details v-if="lastCapture" class="last-capture"><summary>上次截图结果</summary><p class="capture-result" tabindex="0" aria-label="完整截图结果，可左右滚动">{{ lastCapture }}</p></details>
    </div>
    <h2>快捷键 · 工具箱在前台</h2>
    <div class="group">
      <div v-for="[key, text] in foregroundKeys" :key="key" class="pref"><kbd>{{ key }}</kbd>{{ text }}</div>
    </div>
    <p>设置自动保存在本机</p>
  </section>
</template>
<style scoped>
.browse .settings { flex: 1 1 0; min-height: 0; overflow-y: auto; padding: 0 5px 10px 1px; }
h2 { font-size: 13px; margin: 12px 5px 6px; color: var(--ink-2); }
.group { padding: 0 12px; background: color-mix(in srgb, var(--paper-card) 82%, transparent); border: 1px solid var(--line-soft); border-radius: 15px; }
.pref, .slider, .pair { display: flex; align-items: center; }
.pref { min-height: 44px; justify-content: space-between; gap: 6px; font-size: 14px; }
.shortcut { text-align: right; padding: 4px 0; }
.shortcut small { display: block; font-size: 11px; }
.pref + .pref { border-top: 1px solid var(--line-soft); }
.slider { gap: 9px; font-variant-numeric: tabular-nums; }
input { width: clamp(86px, 29vw, 155px); cursor: pointer; accent-color: var(--blue-book); }
.pair,select { padding: 3px; border-radius: 20px; background: var(--paper-warm); }
select { padding: 4px 8px; color: var(--ink); }
.pair button { font-size: 12px; min-height: 26px; padding: 1px 10px; }
.pair [aria-pressed=true] { background: var(--paper-card); color: var(--blue-ink); box-shadow: 0 1px 3px #48250020; }
.settings :deep(button[role=switch]) { min-height: 20px; width: 36px; padding: 3px; background: var(--line-strong); }
.settings :deep(button[aria-checked=true]) { background: var(--blue-book); }
.settings :deep(button[role=switch])::after { content: ''; display: block; background: white; border-radius: 50%; width: 14px; height: 14px; }
.settings :deep(button[aria-checked=true])::after { transform: translateX(16px); }
small, p { color: var(--ink-2); font-size: 12px; }
p { text-align: center; }
.capture-result { white-space: pre-line; text-align: left; line-height: 1.6; color: var(--ink); }
.updates { padding-bottom: 9px; overflow-wrap: anywhere; }
.updates small { display: block; margin: 4px 0; line-height: 1.5; }
.last-capture .capture-result { white-space: pre; overflow-x: auto; padding-bottom: 4px; }
.version { padding: 0 2px; color: var(--blue-ink); text-decoration: underline; text-underline-offset: 3px; }
.version-info { border-bottom: 1px solid var(--line-soft); }
.version-info p { max-height: 160px; overflow: auto; }
.last-capture summary { color: var(--blue-ink); font-size: 12px; padding: 6px 0; cursor: pointer; }
.updates pre { max-height: 160px; margin: 5px 0; overflow: auto; white-space: pre-wrap; font-size: 12px; }
.updates progress { width: 100%; height: 7px; accent-color: var(--blue-book); }
.update-header { flex-wrap: wrap; padding: 6px 0; }
.update-header > span { white-space: nowrap; }
.update-actions { display: flex; margin-left: auto; gap: 4px; }
.update-actions button { padding: 0 6px; }
.updates .install { background: var(--yellow-soft); color: var(--ink); }
.updates .warning { text-align: left; white-space: pre-wrap; }
</style>
