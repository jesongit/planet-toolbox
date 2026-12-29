<script setup lang="ts">
import CaptureResult from './CaptureResult.vue'
import { onUnmounted, ref, watch } from 'vue'
import { editProfileField, readLocalProfile, saveProfile, profileError, type LocalProfile, type Profile } from '../shop-publish'
import { validAccount } from '../records'
const personal = ref(readLocalProfile())
const uidDraft = ref(personal.value?.uid)
const fields = [['nick', '发布昵称'], ['starCode', '星空码']] as const
const problem = ref('')
function refreshProfile() {
  personal.value = readLocalProfile()
  uidDraft.value = personal.value?.uid
  problem.value = ''
}
window.addEventListener('shop-profile', refreshProfile)
onUnmounted(() => window.removeEventListener('shop-profile', refreshProfile))
function editProfile(key: keyof Profile, event: Event) {
  const input = event.target as HTMLInputElement
  if (!personal.value || (event as InputEvent).isComposing) return
  if (key === 'uid' && input.value.trim() && !validAccount(input.value.trim())) {
    problem.value = 'UID 限 1–20 位数字，已保留原账号'
    uidDraft.value = input.value = personal.value.uid
    return
  }
  if (!persist(editProfileField(personal.value, key, input.value))) input.value = personal.value[key]
  if (key === 'uid') uidDraft.value = personal.value.uid
}
function reviewNickname(useRecognition = false) {
  const profile = personal.value
  if (!profile?.recognizedNick) return
  persist({ ...profile, nick: useRecognition ? profile.recognizedNick : profile.nick, reviewed: true })
}
function persist(value: LocalProfile) {
  try {
    const changedUid = personal.value?.uid !== value.uid
    saveProfile(value)
    personal.value = value
    if (changedUid) window.dispatchEvent(new Event('shop-profile'))
    problem.value = value.nick && value.starCode && value.uid ? profileError(value) : ''
    return true
  } catch {
    problem.value = '个人信息保存失败，请核对本机存储'
    return false
  }
}
import BackupPanel from '../BackupPanel.vue'
import { journalTrace, type ResetRequest } from '../journal-actions'
import { settingsPages, type SettingsPage } from '../settings-pages'
const backupPanel = ref<InstanceType<typeof BackupPanel>>()
import DiagnosticsSettings from './DiagnosticsSettings.vue'
import { available, update, updateBusy, checkUpdate, downloadNodes, downloadUpdate, installUpdate, mib, toggleAutomatic } from '../updates'
import DownloadProgress from './DownloadProgress.vue'
import PlanetSettings from './PlanetSettings.vue'
import changelog from '../../CHANGELOG.md?raw'
import cookingLicense from '../../offline/maapetit/v0.2.6-beta.3/LICENSE?raw'
import type { Marks, SyncRestore } from '../backup'
import StorageSettings from './StorageSettings.vue'
import type { Preferences } from '../preferences'

const props = defineProps<{ journalUid: string; accountWarning: string; previewReset: () => ResetRequest; visible: boolean; hotkey: boolean; cookingReady: boolean; captureReady: boolean; screenshotReady: boolean; lastCapture: string; marks: Marks; restore: SyncRestore; warning: string; native: boolean; pinned: boolean; busy: boolean; islandEnabled: boolean; islandBusy: boolean; gdi: { enabled: boolean; forced: boolean; readable: boolean }; gdiBusy: boolean; night: boolean; status: string; refreshing: boolean }>()
const page = defineModel<SettingsPage>('page', { required: true })
watch(() => props.visible && page.value, current => {
  if (current) journalTrace()(`settings_${current}`)
}, { immediate: true })
const showVersion = ref(false)
const prefs = defineModel<Preferences>({ required: true })
const opacity = defineModel<number>('opacity', { required: true })
defineEmits(['pin', 'island', 'gdi', 'theme', 'saveOpacity', 'refresh'])
import { backgroundKeys, foregroundKeys, screenshotWarning, cookingWarning } from '../startup'
import { panelHotkey, panelKeyIssue } from '../enhanced-panel'
</script>
<template>
  <section class="settings" aria-label="工具箱设置">
    <div class="subnav" role="group" aria-label="设置分类">
      <button v-for="(label, id) in settingsPages" :key="id" :aria-pressed="page === id" @click="page = id">
        {{ label }}<span v-if="id === 'about' && available" aria-label="有新版本"> •</span>
      </button>
    </div>
    <div v-show="page === 'personal'" class="settings-panel personal-panel">
      <h2>个人信息</h2>
      <div class="group personal">
        <template v-if="personal">
          <template v-for="[key,name] in fields" :key="key">
            <label class="pref">{{ name }}
              <input type="text" :value="personal[key]" placeholder="未录入"
                @input="editProfile(key, $event)" @compositionend="editProfile(key, $event)" />
            </label>
            <div v-if="key === 'nick' && personal.recognizedNick" class="review">
              <small role="status">识别「{{ personal.recognizedNick }}」· {{ personal.reviewed ? '已核对' : '待核对' }}</small>
              <button v-if="!personal.reviewed && personal.nick" class="refresh" @click="reviewNickname()">确认当前昵称</button>
              <button v-if="personal.nick !== personal.recognizedNick" class="refresh" @click="reviewNickname(true)">采用识别值</button>
            </div>
          </template>
          <label class="pref">UID
            <input v-model="uidDraft" type="text" inputmode="numeric" placeholder="未录入"
              @change="editProfile('uid', $event)" @keydown.enter="!$event.isComposing && ($event.target as HTMLInputElement).blur()" />
          </label>
          <small v-if="personal.uid && uidDraft !== personal.uid" class="warning" role="alert">更换 UID 会切换手账，清空昵称和星空码</small>
          <small v-else-if="!personal.uid">填入 UID 或在游戏手机首页按 Alt+W 绑定手账</small>
          <small v-else>商店 Alt+W 会公开昵称、星空码、UID 和本页商品</small>
          <small v-if="problem" class="warning" role="alert">{{ problem }}</small>
        </template>
        <small v-else class="warning" role="alert">无法读取个人信息，已保留原记录。</small>
      </div>
      <h2>手账备份</h2>
      <div class="group">
        <div v-if="warning || accountWarning" class="warning" role="alert">{{ warning || accountWarning }}</div>
        <div v-else-if="journalUid !== personal?.uid" role="status">当前手账 UID {{ journalUid }}，请切回设置里的 UID 再备份。</div>
        <BackupPanel ref="backupPanel" v-if="personal && journalUid && journalUid === personal.uid" :key="journalUid" :marks="marks" :restore="restore" :personal="personal" :visible="visible && page === 'personal'" :warning="warning"
          :blocked="uidDraft !== personal.uid" />
      </div>
    </div>
    <div v-show="page === 'general'" class="settings-panel general-panel">
      <div class="group">
        <div class="pref">主题<div class="pair">
          <button :aria-pressed="!night" @click="night && $emit('theme')">日间</button>
          <button :aria-pressed="night" @click="!night && $emit('theme')">夜间</button>
        </div></div>
        <label class="pref">背景不透明度<span class="slider"><input v-model.number="opacity" aria-label="设置背景不透明度" type="range" min="30" max="100" @change="$emit('saveOpacity')" />{{ opacity }}%</span></label>
        <div v-if="native" class="pref">窗口置顶<button role="switch" aria-label="窗口置顶" :disabled="busy" :aria-checked="pinned" @click="$emit('pin')" /></div>
        <div v-if="native" class="pref" :title="gdi.forced ? '正常启动后恢复原有设置' : '开启后，WGC 采集失败时可使用 GDI 备用采集'">
          {{ gdi.forced ? '本次强制使用 GDI' : !gdi.readable && !gdiBusy ? 'GDI 备用设置不可用' : 'GDI 备用采集' }}
          <button role="switch" aria-label="GDI 备用采集" :disabled="gdiBusy || gdi.forced || !gdi.readable" :aria-checked="gdi.enabled || gdi.forced" @click="$emit('gdi')" />
        </div>
        <div v-if="native" class="pref" title="关闭后仍会显示临时提醒">常驻顶部悬浮窗<button role="switch" aria-label="常驻顶部悬浮窗" :disabled="islandBusy" :aria-checked="islandEnabled" @click="$emit('island')" /></div>
        <div class="pref">显示最近查看<button role="switch" aria-label="显示最近查看" :aria-checked="prefs.showRecent" @click="prefs.showRecent = !prefs.showRecent" /></div>
        <label class="pref">市场自动刷新<select v-model.number="prefs.minutes" aria-label="市场自动刷新">
          <option v-for="n in [5,10,15]" :key="n" :value="n">{{ n === 5 ? '5 分钟（商店 10 分钟）' : `每 ${n} 分钟` }}</option>
        </select></label>
        <div class="pref market-status"><small role="status">{{ status || '等待更新' }}</small><button class="refresh" :disabled="refreshing" @click="$emit('refresh')">{{ refreshing ? '刷新中…' : '↻ 立即刷新' }}</button></div>
      </div>
    </div>
    <div v-show="page === 'shortcuts'" class="settings-panel shortcuts-panel">
      <h2>游戏与全局</h2>
      <div class="group">
        <div v-for="[key, text, detail] in backgroundKeys" :key="key" class="pref" :title="detail">
          <kbd>{{ key }}</kbd>{{ text }}
        </div>
        <div v-if="native && panelHotkey !== 'hidden'" class="pref">
          <kbd>Alt + M</kbd>{{ panelHotkey === 'off' ? '插件窗口 · 需开启增强辅助' : '打开或关闭插件窗口' }}
        </div>
        <div v-if="native && panelKeyIssue" class="warning" role="alert">Alt+M {{ panelKeyIssue }}，可在增强页手动开关</div>
        <div v-if="native && !screenshotReady" class="warning" role="alert">{{ screenshotWarning }}</div>
        <div v-if="native && !hotkey" class="warning" role="alert">Alt+Q 不可用，可从托盘打开，检查占用后重启</div>
        <div v-if="native && !cookingReady" class="warning" role="alert">{{ cookingWarning }}</div>
        <div v-if="native && !captureReady" class="warning" role="alert">Alt+W 被占用，单次和持续录入均不可用</div>
        <details v-if="lastCapture" class="last-capture"><summary>上次截图结果</summary><p class="capture-result" tabindex="0" aria-label="完整截图结果，可左右滚动"><CaptureResult :text="lastCapture" /></p></details>
      </div>
      <h2>工具箱内</h2>
      <div class="group">
        <div v-for="[key, text] in foregroundKeys" :key="key" class="pref"><kbd>{{ key }}</kbd>{{ text }}</div>
      </div>
    </div>
    <div v-show="page === 'about'" class="settings-panel about-panel">
      <template v-if="native">
        <h2>诊断</h2>
        <DiagnosticsSettings :native="native" :visible="visible && page === 'about'" />
      </template>
      <h2>版本与更新</h2>
      <div class="group updates">
        <div class="pref update-header">
          <span>星笺工具箱 <button class="version" title="更新记录与第三方许可" :aria-label="`v${update.version} 更新记录与第三方许可`" :aria-expanded="showVersion" @click="showVersion = !showVersion">v{{ update.version }}</button></span>
          <div v-if="native" class="update-actions">
            <button v-if="update.release?.available" class="refresh install" :disabled="updateBusy" @click="installUpdate">{{ update.installing ? '更新中…' : '更新并重启' }}</button>
            <button class="refresh" :disabled="updateBusy" @click="checkUpdate()">{{ update.checking ? '检查中…' : '检查更新' }}</button>
          </div>
        </div>
        <small v-if="update.installError" class="warning" role="alert" @vue:mounted="$event.el?.scrollIntoView({ block: 'nearest' })">更新未完成。{{ update.installError }}</small>
        <small v-if="update.recovery" class="warning" role="alert">{{ update.recovery }}</small>
        <div v-if="update.status || update.checked" class="check-status">
          <small v-if="update.status" role="status">{{ update.status }}</small>
          <small v-if="update.checked">上次检查 {{ update.checked }}</small>
        </div>
        <DownloadProgress v-if="update.installing && update.progress" label="更新下载进度" :downloaded="update.progress.downloaded" :total="update.progress.total" />
        <PlanetSettings v-if="native" :visible="visible && page === 'about'" />
        <div v-if="native" class="pref">后台自动检查<button role="switch" aria-label="后台自动检查更新" :aria-checked="update.automatic" @click="toggleAutomatic" /></div>
        <div v-if="update.release && downloadNodes.length" class="manual-download" role="group" aria-label="手动下载">
          <div class="manual-heading">手动下载 v{{ update.release.version }}<small>仅保存，不安装</small></div>
          <div class="nodes">
            <button v-for="node in downloadNodes" :key="node.id" class="refresh"
              :disabled="updateBusy" :aria-label="`从${node.name}下载`" @click="downloadUpdate(node.id)">
              <svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
                <path d="M8 2v8m-3-3 3 3 3-3M2 10v2a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2v-2" />
              </svg>
              {{ node.name }}
            </button>
          </div>
          <small v-if="update.downloadMessage" role="status">{{ update.downloadMessage }}</small>
          <small v-if="update.downloadError" class="warning" role="alert">{{ update.downloadError }}</small>
          <DownloadProgress v-if="update.downloading && update.progress" label="手动下载进度" :downloaded="update.progress.downloaded" :total="update.progress.total" />
        </div>
        <div v-if="showVersion" class="version-info">
          <p class="capture-result" tabindex="0" aria-label="更新记录">{{ changelog }}</p>
          <small>烹饪模板 · MaaPetit v0.2.6-beta.3 · AGPL-3.0</small>
          <pre tabindex="0" aria-label="识别模板许可全文">{{ cookingLicense }}</pre>
        </div>
        <template v-if="update.release?.available">
          <small><template v-if="update.release.size > 0">更新包 {{ mib(update.release.size) }} · </template>成功后清理本次回滚备份</small>
          <p class="capture-result">{{ update.release.notes }}</p>
        </template>
      </div>
      <template v-if="native">
        <h2>本机存储</h2>
        <StorageSettings :journal-uid="journalUid" :visible="visible && page === 'about'" :installing="update.installing" :blocked="!journalUid || !!backupPanel?.busy" :preview-reset="previewReset" />
      </template>
    </div>
  </section>
</template>
<style scoped>
.review { padding-bottom: 6px; border-bottom: 1px solid var(--line-soft); overflow-wrap: anywhere; }
.review button { margin: 0 6px 4px 0; }
.personal input { cursor: text; width: 70%; min-width: 0; height: 29px; padding: 0 8px; border: 1px solid var(--line-strong); border-radius: 8px; font-size: 13px; }
.personal small { display: block; padding: 5px 0 10px; line-height: 1.55; }
.browse .settings { display: flex; flex-direction: column; flex: 1 1 0; min-height: 0; }
.subnav { flex: none; }
.settings-panel { flex: 1 1 0; min-height: 0; overflow-y: auto; padding: 0 3px 8px 1px; }
.settings-panel > h2:first-of-type { margin-top: 1px; }
.market-status { flex-wrap: wrap; padding: 5px 0; }
.market-status small { flex: 1 1 150px; overflow-wrap: anywhere; }
.market-status button { margin-left: auto; }
.shortcuts-panel .pref { min-height: 28px; font-size: 13px; }
.shortcuts-panel kbd { flex: none; font-size: 12px; }
h2 { font-size: 13px; margin: 12px 5px 6px; color: var(--ink-2); }
.group { padding: 0 12px; background: color-mix(in srgb, var(--paper-card) 82%, transparent); border: 1px solid var(--line-soft); border-radius: 15px; }
.pref, .slider, .pair { display: flex; align-items: center; }
.pref { min-height: 44px; justify-content: space-between; gap: 6px; font-size: 14px; }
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
.capture-result { white-space: pre-line; text-align: left; line-height: 1.6; color: var(--ink); }
.updates { padding-bottom: 2px; overflow-wrap: anywhere; }
.updates small { display: block; margin: 4px 0; line-height: 1.5; }
.last-capture .capture-result { white-space: pre; overflow-x: auto; padding-bottom: 4px; }
.version { padding: 0 2px; color: var(--blue-ink); text-decoration: underline; text-underline-offset: 3px; }
.version-info { border-bottom: 1px solid var(--line-soft); }
.version-info p { max-height: 160px; overflow: auto; }
.last-capture summary { color: var(--blue-ink); font-size: 12px; padding: 6px 0; cursor: pointer; }
.updates pre { max-height: 160px; margin: 5px 0; overflow: auto; white-space: pre-wrap; font-size: 12px; }
.update-header { flex-wrap: wrap; padding: 6px 0; }
.update-header > span { white-space: nowrap; }
.update-actions { display: flex; margin-left: auto; gap: 4px; }
.update-actions button { padding: 0 6px; }
.updates .install { background: var(--yellow-soft); color: var(--ink); }
.updates .warning { text-align: left; white-space: pre-wrap; }
.check-status { display: flex; align-items: baseline; flex-wrap: wrap; justify-content: space-between; gap: 0 8px; padding-bottom: 4px; }
.manual-download { border-top: 1px solid var(--line-soft); padding: 6px 0 8px; }
.manual-heading, .nodes { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
.manual-heading { font-size: 13px; justify-content: space-between; margin-bottom: 5px; }
.nodes button { display: inline-flex; align-items: center; gap: 4px; min-height: 30px; max-width: 100%; padding: 4px 9px; background: var(--paper-warm); white-space: normal; }
.nodes svg { flex-shrink: 0; }
</style>
