<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, provide, ref, watch } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import CaptureResult from './components/CaptureResult.vue'
import { mergeScan } from './capture'
import { createAutoUnlock } from './autoUnlock'
import { scanProfile } from './profile-scan'
import { readProfile, recordIdentity } from './shop-publish'
import { scanFrame, stopCapture } from './capture-client'
import type { Item } from './catalog-core'
import { createManualCapture, publishOnce } from './manual-capture'
import { useWindowVisible } from './window-visible'
import { checkIdleCache } from './storage'
import { flushRecords } from './records'
import { useBrowse, pages as tabs, channels, books, labelOf } from './components/useBrowse'
import Tools from './components/Tools.vue'
import Daily from './components/Daily.vue'
import FruitKing from './components/FruitKing.vue'
import WindowPin from './components/WindowPin.vue'
import { pinned, pinBusy as busy, restorePin, togglePin } from './window-pin'
import HeaderLinks from './components/HeaderLinks.vue'
import StartupNotice from './components/StartupNotice.vue'
import UpdateNotice from './components/UpdateNotice.vue'
import { available, preserveBackups, update, useUpdates, waitForSettings } from './updates'
import { checkPlanetData, planet } from './planet-update'
import { parsePreferences, preferencesKey, savedSettingsValid } from './preferences'
import PinButton from './components/PinButton.vue'
import ItemIcon from './components/ItemIcon.vue'
import ItemSummary from './components/ItemSummary.vue'
import { mayRestoreMaster } from './enhanced-master'
import MarkButtons from './components/MarkButtons.vue'
import { useJournal } from './components/useJournal'
import { journalProfileKey, playerWaitKey, selectJournalKey } from './components/journalAccounts'
import { journalTrace } from './journal-actions'
import { createNotice } from './notice'
import { useOfferContact } from './offer-contact'
import { nextSettingsPage, type SettingsPage } from './settings-pages'

const Islands = defineAsyncComponent(() => import('./Islands.vue'))
const HybridRoutes = defineAsyncComponent(() => import('./components/HybridRoutes.vue'))
const Achievement = defineAsyncComponent(() => import('./components/Achievement.vue'))
const FriendInfo = defineAsyncComponent(() => import('./components/FriendInfo.vue'))
const Settings = defineAsyncComponent(() => import('./components/Settings.vue'))
const RecipeSlots = defineAsyncComponent(() => import('./components/RecipeSlots.vue'))
const Offers = defineAsyncComponent(() => import('./components/Offers.vue'))

// 子组件挂载时可能会写入默认值，先检查保存的原始设置。
const settingsValid = isTauri() && savedSettingsValid()
const themeKey = 'xingjian.toolbox.theme'
const night = ref(false)
try { night.value = localStorage.getItem(themeKey) === 'night' } catch { preserveBackups() }
watch(night, enabled => {
  document.documentElement.dataset.theme = enabled ? 'night' : 'day'
}, { immediate: true })
function switchTheme() {
  night.value = !night.value
  try { localStorage.setItem(themeKey, night.value ? 'night' : 'day') }
  catch { notify('本次主题仅在当前窗口生效') }
}
const opacityKey = 'xingjian.toolbox.opacity'
const opacity = ref(78)
try {
  const saved = Number(localStorage.getItem(opacityKey))
  if (saved >= 30 && saved <= 100) opacity.value = saved
} catch { preserveBackups() }
function saveOpacity() {
  try { localStorage.setItem(opacityKey, String(opacity.value)) }
  catch { notify('本次背景调整仅在当前窗口生效') }
}
const input = ref<HTMLInputElement>()
const results = ref<HTMLElement>()
const tools = ref<InstanceType<typeof Tools>>()
const daily = ref<InstanceType<typeof Daily>>()
const dailyPage = ref('每日')
const native = isTauri()
const windowVisible = useWindowVisible(native)
const message = ref('')
let timer: number
function showToast(text: string) {
  message.value = text
  clearTimeout(timer)
  if (text) timer = window.setTimeout(() => { message.value = '' }, 2400)
}
const notify = createNotice(native ? invoke : undefined, showToast)
watch(() => planet.upgradeRequired, required => {
  if (required) void notify('游戏资料结构已更新，请升级工具箱后再重试。')
})
const prefs = ref(parsePreferences(null))
try { prefs.value = parsePreferences(localStorage.getItem(preferencesKey)) }
catch { preserveBackups(); notify('无法读取偏好，已使用默认设置') }
watch(prefs, value => {
  try { localStorage.setItem(preferencesKey, JSON.stringify(value)) }
  catch { notify('偏好仅在本次运行生效') }
}, { deep: true })
const waitForPlayer = native && mayRestoreMaster()
const { ready, account, accountWarning, boundUid, selectPlayer, playerWait, journalProfile, profileChanged, currentPlayer, mayRecordProfile, readable, marks, gameRecord,
  fixed, recent, warning, remember, toggleFixed, record, restore, resetting, prepareReset, applyGame } = useJournal(notify, waitForPlayer)
provide(selectJournalKey, selectPlayer)
provide(playerWaitKey, playerWait)
provide(journalProfileKey, journalProfile)
window.addEventListener('shop-profile', profileChanged)
const boundJournal = computed(() => !!account.value && account.value.uid === boundUid.value)
const valueOf = (item: Item) => marks.value[item.key] ?? 0
const { navigate, islandView, hybridView, initialSpecies, query, tab, book, channel, sorts, sort, filters, filter, rows, shortcuts, quick, openSearch, cyclePage, cycleBook,
  canFilter, refreshing, marketVisible, status, refresh, catalogStatus, retryCatalog } = useBrowse({ fixed, recent }, valueOf, prefs.value, windowVisible)
const settingsLoaded = ref(false)
const settingsPage = ref<SettingsPage>('personal')
watch(tab, (next, previous) => {
  if (next === 'settings') settingsLoaded.value = true
  if (previous === 'settings' && next !== previous) document.querySelector<HTMLDialogElement>('.backup-panel dialog[open]')?.close()
})
const { contactBusy, copyContact } = useOfferContact({
  account: () => account.value,
  copy: value => navigator.clipboard.writeText(value),
  remember, notify, local: showToast,
  visit: code => invoke<void>('visit_planet', { code }),
})
const pageSize = 30
const index = ref(0)
const selected = computed(() => rows.value[index.value])
const page = computed(() => Math.floor(index.value / pageSize))
const pages = computed(() => Math.ceil(rows.value.length / pageSize))
const visible = computed(() => rows.value.slice(page.value * pageSize, (page.value + 1) * pageSize))

function focusSearch(select = false) {
  input.value?.focus()
  if (select) input.value?.select()
}
function move(to: number) {
  index.value = Math.max(0, Math.min(to, rows.value.length - 1))
  nextTick(() => results.value?.querySelector('.selected')?.scrollIntoView({ block: 'nearest' }))
}
watch([rows, query, tab, book, channel, filter, sort], ([next, ...params], [before, ...old]) => {
  if (params.some((value, i) => value !== old[i])) {
    move(0)
    results.value?.scrollTo(0, 0)
    if (!composing.value) focusSearch()
    return
  }
  // 置顶、换食材及市场更新后，选择继续跟随原条目。
  const position = next.findIndex(item => item.key === before[index.value]?.key)
  if (position >= 0 && position !== index.value) move(position)
  else if (index.value >= next.length) move(next.length - 1)
})
function reset() {
  query.value = ''
  openSearch()
  focusSearch()
}
function activateResult(card: Item) {
  if (recent.value[0] !== card.key) void remember(card)
  if (card.kind === 'hybrids') navigate('atlas', 'hybrids', card.id)
}
function selectResult(event: MouseEvent, card: Item, position: number) {
  if (tab.value !== 'quick' || !(event.target instanceof Element)) return
  // Controls handle their own actions, including confirmation and persistence.
  if (event.target.closest('button, input, select, textarea, a, dialog') || window.getSelection()?.toString()) return
  index.value = position
  activateResult(card)
}
function mark(item: Item, value: number) {
  if (!item.max || value > item.max || value === valueOf(item)) return
  record(item, value)
  focusSearch()
}

type GdiPolicy = { enabled: boolean; forced: boolean; readable: boolean }
const gdi = ref<GdiPolicy>({ enabled: false, forced: false, readable: false })
const gdiBusy = ref(false)
async function syncGdi(enabled?: boolean) {
  if (!native || gdiBusy.value) return
  gdiBusy.value = true
  try {
    // Native setup restores the preference before capture starts. Mounting the
    // WebView must never write its default over an existing preference.
    gdi.value = enabled === undefined
      ? await invoke<GdiPolicy>('gdi_status')
      : await invoke<GdiPolicy>('gdi_set', { enabled })
    if (!gdi.value.readable) { preserveBackups(); notify('无法读取 GDI 备用设置，已保留原文件') }
  } catch (error) {
    preserveBackups()
    notify(typeof error === 'string' ? error : '无法同步 GDI 备用设置，请重试')
  } finally { gdiBusy.value = false }
}
const islandKey = 'xingjian.toolbox.island'
const islandEnabled = ref(true)
const islandBusy = ref(false)
async function syncIsland(enabled = islandEnabled.value) {
  if (!native || islandBusy.value) return
  islandBusy.value = true
  const dark = night.value
  try {
    await invoke<void>('island_set', { enabled, dark })
    if (enabled !== islandEnabled.value) {
      islandEnabled.value = enabled
      try { localStorage.setItem(islandKey, String(enabled)) }
      catch { notify('顶部悬浮窗偏好仅在本次运行生效') }
    }
  } catch { notify('顶部悬浮窗设置未生效，请重试') }
  finally {
    islandBusy.value = false
    // A theme change during a native call must use the confirmed switch state.
    if (night.value !== dark) void syncIsland()
  }
}
watch(night, () => { void syncIsland() })
const hotkey = ref(false)
function pin() { void togglePin(notify) }
async function hide() {
  if (!native) return
  try { await invoke('hide_window') }
  catch { notify('收起失败，请重试') }
}
function reveal() {
  nextTick(() => focusSearch(true))
}
const composing = ref(false)
function keys(event: KeyboardEvent) {
  if (document.querySelector('dialog[open]') || composing.value || event.isComposing || event.keyCode === 229 || event.defaultPrevented) return
  const key = event.key.toLowerCase()
  if (key === 'escape' && !event.altKey && !event.ctrlKey) {
    event.preventDefault()
    if (!event.repeat) {
      if (tab.value === 'recommend' && daily.value?.dismiss()) return
      if (query.value) { query.value = ''; focusSearch() }
      else if (!pinned.value && !busy.value) void hide()
    }
    return
  }
  if (event.target instanceof HTMLSelectElement && !(event.ctrlKey && key === 'k')) return
  const editing = event.target instanceof HTMLTextAreaElement || (event.target instanceof HTMLInputElement && event.target !== input.value)
    || (event.target instanceof HTMLElement && event.target.isContentEditable)
  if (key === 'tab' && !editing && !event.ctrlKey && !event.altKey && !event.metaKey &&
      (!event.shiftKey || tab.value === 'atlas' || tab.value === 'settings')) {
    event.preventDefault()
    if (!event.repeat) {
      if (!event.shiftKey) cyclePage()
      else if (tab.value === 'settings') settingsPage.value = nextSettingsPage(settingsPage.value)
      else cycleBook()
      focusSearch()
    }
    return
  }
  if (event.ctrlKey && key === 'k') {
    event.preventDefault()
    reveal()
  } else if (editing || islandView.value || hybridView.value || tab.value === 'settings' || tab.value === 'recommend' || tab.value === 'tools') return
  else if (!event.ctrlKey && !event.altKey) {
    if (key === 'arrowdown' || key === 'arrowup') {
      event.preventDefault()
      focusSearch()
      move(index.value + (key === 'arrowdown' ? 1 : -1))
    } else if (key === 'enter' && event.target === input.value && selected.value?.kind === 'hybrids') {
      event.preventDefault()
      if (!event.repeat) activateResult(selected.value)
    }
  }
}
const cookingReady = ref(true)
const captureReady = ref(true)
const screenshotReady = ref(true)
const lastCapture = ref('')
let disposed = false
let exiting = false
const availableForCapture = () => !disposed && !exiting && !update.installing && !resetting.value
function previewReset() {
  const request = prepareReset(
    all => !disposed && !exiting && !update.installing && windowVisible.value && tab.value === 'settings' && settingsPage.value === 'about'
      && (!all || tools.value?.busy === false),
    async () => {
      if (!tools.value) throw Error()
      await tools.value.syncReminder()
    },
  )
  return { ...request, async confirm(all: boolean) {
    await request.confirm(all)
    lastCapture.value = ''
  } }
}
const autoUnlock = createAutoUnlock({
  available: () => availableForCapture() && !manual.busy(),
  take: token => invoke<ArrayBuffer>('auto_unlock_take', { token }),
  scan: frame => scanFrame(frame, true),
  readable,
  readError: () => {
    journalTrace()('account_blocked')
    return accountWarning.value
  },
  valid: token => invoke<boolean>('auto_unlock_valid', { token }),
  finish: (token, message, outcome, identity, confirmed) =>
    invoke<boolean>('auto_unlock_finish', { token, message, outcome, identity, confirmed }),
  marks: () => marks.value,
  save: (next, canCommit, radiantKey) => restore(next, true, canCommit, radiantKey ? { radiantKey } : 'auto-unlock'),
})
const manual = createManualCapture({
  available: availableForCapture,
  run: async (token, current, task) => {
    const scope = account.value
    const valid = async () => current() && await invoke<boolean>('codex_valid', { token }) && current() && scope === account.value
    autoUnlock.cancel()
    const frame = await invoke<ArrayBuffer>('capture_codex', { token })
    if (!current()) return ''
    task.outcome = 'uncertain'
    const identity = scanProfile(frame)
    if (identity) {
      task.outcome = 'profile_failed'
      if ('uid' in identity && (!mayRecordProfile(identity.uid) || !await currentPlayer()))
        return '正在使用其他手账，已保留设置里的个人信息'
      if (!('pixels' in identity)) {
        if (!await valid()) return ''
        if ('starCode' in identity) task.outcome = 'profile'
        return recordIdentity(identity)
      }
      const { width, pixels, uid } = identity
      const previous = readProfile()
      if (!previous) return '发布资料读取失败，已保留原记录'
      let nick = '', failure: string | undefined
      try {
        nick = await invoke<string>('recognize_nickname', { width, pixels })
      } catch (error) {
        failure = typeof error === 'string' ? error : '昵称识别失败，请在设置页填写'
      }
      if (!await valid()) return ''
      if (!failure) task.outcome = 'profile'
      return recordIdentity({ uid, nick, failure }, previous.uid)
    }
    const scan = await scanFrame(frame, false)
    if (!current()) return ''
    if ('tab' in scan) {
      if (scope !== account.value || !boundJournal.value || !await currentPlayer()) {
        task.outcome = 'shop_skipped'
        return accountWarning.value || '当前手账与发布账号不同，未上架'
      }
      return publishOnce(task, scan, readProfile(), (profile, ids, names) =>
        invoke('publish_shop', { token, profile, ids, names }))
    }
    task.outcome = 'read_failed'
    const available = await readable()
    if (!current()) return ''
    if (!available || !scope || scope !== account.value) {
      journalTrace()(scope ? 'account_stale' : 'account_blocked')
      throw Error(accountWarning.value || '手账已切换，请重新录入')
    }
    const result = mergeScan(scan, marks.value)
    const page = JSON.stringify([scope.uid, scan])
    if (result.changed) {
      task.outcome = 'save_failed'
      if (!await restore(result.marks, true, valid, 'manual-capture', result.removed)) throw Error(warning.value || '手账保存失败')
      task.saved = { entries: result.entries, removed: result.removed }
    } else if (task.session.lastScan === page) {
      task.outcome = 'duplicate'
      return ''
    }
    task.session.lastScan = page
    const outcome = result.entries.length ? (result.skipped ? 'mixed' : 'saved') : (result.removed.length ? 'cleared' : 'unchanged')
    task.outcome = (scan.proficiency ? 'proficiency_' : '') + outcome
    return result.message
  },
  report: text => { lastCapture.value = text },
  finish: (token, message, outcome, saved) => invoke('codex_notice', { token, message, outcome, saved }),
  fallback: text => { void notify(text) },
})
function cancelCaptures() {
  manual.cancel()
  autoUnlock.cancel()
  stopCapture()
}
watch(() => update.installing, installing => { if (installing) cancelCaptures() }, { flush: 'sync' })
watch(resetting, active => { if (active) cancelCaptures() }, { flush: 'sync' })
watch(account, () => {
  autoUnlock.cancel()
  lastCapture.value = ''
}, { flush: 'sync' })
async function beforeExit() {
  exiting = true
  cancelCaptures()
  try {
    await flushRecords()
    await invoke('finish_exit')
  } catch { notify('退出前无法确认保存状态') }
}
const unlisten: (() => void)[] = []
let unlockListeners: Promise<unknown> | undefined
let settingsRead = false
const settingReads: Promise<boolean>[] = []
let planetTimer: number | undefined
onMounted(() => {
  focusSearch()
  window.addEventListener('keydown', keys)
  if (!native) return
  planetTimer = window.setInterval(() => void checkPlanetData(), 6 * 60 * 60 * 1000)
  try { islandEnabled.value = localStorage.getItem(islandKey) !== 'false' }
  catch { preserveBackups(); notify('无法读取顶部悬浮窗偏好，已使用默认设置') }
  void syncIsland()
  settingReads.push(syncGdi().then(() => gdi.value.readable))
  const pinRead = restorePin()
  settingReads.push(pinRead)
  void pinRead.then(ok => { if (!ok) notify('无法恢复置顶状态') })
  invoke<boolean>('hotkey_ready').then(ready => { hotkey.value = ready }).catch(() => { hotkey.value = false })
  invoke<{ ready: boolean }>('cooking_status').then(state => { cookingReady.value = state.ready })
    .catch(() => { cookingReady.value = false })
  function subscribe<T = void>(event: string, action: (payload: T) => void) {
    return listen<T>(event, ({ payload }) => action(payload)).then(stop => {
      if (disposed) stop()
      else unlisten.push(stop)
    }).catch(() => notify('无法接收工具箱事件，请重启工具箱'))
  }
  subscribe('toolbox-focus', reveal)
  subscribe('toolbox-before-exit', beforeExit)
  subscribe<[number, number]>('codex-capture', ([token, runId]) => manual.receive(token, runId))
  subscribe<number>('codex-cancel', manual.cancel)
  const resultListener = subscribe<string>('auto-unlock-result', text => {
    if (availableForCapture() && !manual.busy()) lastCapture.value = text
  })
  const unlockListener = subscribe<number>('auto-unlock', autoUnlock.receive)
  // Register before native restoration, without making a stalled event subscription fail startup.
  unlockListeners = Promise.race([
    Promise.allSettled([resultListener, unlockListener]),
    new Promise(resolve => window.setTimeout(resolve, 300)),
  ])
  invoke<boolean>('codex_hotkey_ready').then(ready => {
    captureReady.value = ready
    if (!ready) notify('Alt+W 不可用，请检查其他应用的快捷键占用后重启工具箱')
  }).catch(() => { captureReady.value = false })
  invoke<boolean>('screenshot_hotkey_ready').then(ready => { screenshotReady.value = ready })
    .catch(() => { screenshotReady.value = false })
})
useUpdates(native, ready.then(async ok => {
  if (ok) {
    await unlockListeners
    if (settingsValid) settingsRead = await waitForSettings(settingReads)
  }
  return ok
}), windowVisible, () => settingsRead)
if (native) watch(() => update.startupFinished, started => {
  if (!started || update.recovery) return
  window.requestIdleCallback(() => {
    try {
      void checkIdleCache(invoke, () => disposed || exiting || update.installing || !!update.recovery, localStorage)
    } catch { /* 受限账户可能无法访问 localStorage。 */ }
  })
}, { once: true })
onUnmounted(() => {
  disposed = true
  clearInterval(planetTimer)
  cancelCaptures()
  unlisten.forEach(stop => stop())
  window.removeEventListener('keydown', keys)
  window.removeEventListener('shop-profile', profileChanged)
  void notify('')
})
</script>

<template>
  <main :style="{ '--opacity': opacity + '%' }" @compositionstart="composing = true" @compositionend="composing = false">
    <header data-tauri-drag-region>
      <h1 data-tauri-drag-region title="拖动窗口"><img class="brand" src="/brand/brand-wordmark-v3-280.webp" alt="星布谷星笺" /><span>工具箱</span></h1>
      <HeaderLinks :native="native" @notify="notify" />
      <WindowPin v-if="native" @notify="notify" />
    </header>
    <StartupNotice :cooking-ready="cookingReady" :screenshot-ready="screenshotReady" />
    <UpdateNotice v-if="native && windowVisible" />
    <div class="browse">
      <div class="search">
        <input ref="input" v-model="query" autocomplete="off" spellcheck="false" aria-label="搜索" placeholder="搜索全部 · 名称、拼音、材料、玩家号…" @click="tab !== 'quick' && openSearch()" />
        <button v-if="query" aria-label="清空搜索" @click="query = ''; focusSearch()">×</button>
        <kbd v-else title="聚焦搜索框">Ctrl+K</kbd>
      </div>
      <nav aria-label="主菜单">
        <button v-for="(label, id) in tabs" :key="id" :aria-pressed="tab === id" @click="navigate(id); focusSearch()">{{ label }}<span v-if="id === 'settings' && available" aria-label="有新版本" style="color:var(--blue-ink)"> •</span></button>
      </nav>
      <Tools ref="tools" :garden-visible="windowVisible && tab === 'recommend' && dailyPage === '培育'" v-show="tab === 'tools'" :wait-for-player="waitForPlayer" :visible="windowVisible && tab === 'tools'" :resetting="resetting" :marks="marks"
        :account="account" :account-warning="accountWarning" :can-share="boundJournal && !warning" :apply-game="applyGame" :game-record="gameRecord" @notify="notify" />
      <template v-if="tab === 'recommend'">
        <div class="subnav" role="group" aria-label="日常分类">
          <button v-for="label in ['每日','培育']" :key="label" :aria-pressed="dailyPage === label" @click="dailyPage = label">{{ label }}</button>
        </div>
        <Daily v-if="dailyPage === '每日'" ref="daily" :key="account?.uid" :account="account" :account-warning="accountWarning" @notify="notify" />
        <FruitKing v-else :key="account?.uid" :uid="account?.uid || ''" :warning="accountWarning || warning"
          :marks="marks" :resetting="resetting" :session="tools?.enhanced?.gardenSession ?? 0" :visible="windowVisible"
          :snapshot="tools?.enhanced?.gardenCache" :pending="tools?.enhanced?.gardenPending"
          :read="tools?.enhanced?.readGarden" />
      </template>
      <Settings v-if="settingsLoaded" :journal-uid="account?.uid ?? ''" :account-warning="accountWarning" :visible="windowVisible && tab === 'settings'" :hotkey="hotkey" :capture-ready="captureReady" :cooking-ready="cookingReady" :screenshot-ready="screenshotReady" :last-capture="lastCapture" v-show="tab === 'settings'" :marks="marks" :restore="restore" :warning="warning" v-model="prefs" v-model:opacity="opacity" :night="night"
        v-model:page="settingsPage" :preview-reset="previewReset" :gdi="gdi" :gdi-busy="gdiBusy" @gdi="syncGdi(!gdi.enabled)"
        :island-enabled="islandEnabled" :island-busy="islandBusy" @island="syncIsland(!islandEnabled)"
        :native="native" :pinned="pinned" :busy="busy" @pin="pin" :status="status" :refreshing="refreshing" @theme="switchTheme" @save-opacity="saveOpacity" @refresh="refresh" />
      <template v-if="tab !== 'settings' && tab !== 'recommend' && tab !== 'tools'">
        <div v-if="tab === 'atlas'" class="subnav atlas" role="group" :aria-label="tabs.atlas + '分类'">
          <button v-for="(label, id) in books" :key="id" :aria-pressed="book === id" @click="navigate('atlas', id); focusSearch()">{{ label }}</button>
        </div>
        <Islands v-if="islandView" :explore="false" />
        <HybridRoutes v-else-if="hybridView" :initial-species="initialSpecies" @notify="notify" />
        <template v-else>
        <div v-if="tab === 'market'" class="subnav" role="group" aria-label="市场分类">
          <button v-for="(label, id) in channels" :key="id" :aria-pressed="channel === id" @click="channel = id; focusSearch()">{{ label }}</button>
        </div>
        <div class="tools" :class="{ 'market-issue': marketVisible && /失败|限流/.test(status) }">
          <span v-if="quick">{{ prefs.showRecent ? '固定优先 · 最近查看' : '仅显示固定' }}</span>
          <span v-else>{{ rows.length }} {{ tab === 'market' ? '种商品' : '项' }}</span>
          <div v-if="marketVisible" class="market-status" role="status" :title="status">{{ status }}</div>
          <select v-if="sorts" v-model="sort" aria-label="图鉴排序" :class="{ active: sort !== 'default' }">
            <option v-for="(label, id) in sorts" :key="id" :value="id">{{ label }}</option>
          </select>
          <select v-if="canFilter" v-model="filter" aria-label="标记进度" :class="{ active: filter !== 'all' }">
            <option v-for="(label, id) in filters" :key="id" :value="id">{{ tab === 'atlas' && book === 'achievements' && id === 'partial' ? '未完成' : label }}</option>
          </select>
          <button v-if="tab === 'market'" class="refresh" :disabled="refreshing" @click="refresh()">{{ refreshing ? '刷新中…' : '↻ 刷新' }}</button>
          <div v-if="pages > 1" class="pager">
            <button aria-label="上一页" :disabled="!page" @click="move((page - 1) * pageSize); focusSearch()">‹</button>
            {{ page + 1 }}/{{ pages }}
            <button aria-label="下一页" :disabled="page + 1 >= pages" @click="move((page + 1) * pageSize); focusSearch()">›</button>
          </div>
        </div>
        <div v-if="warning || accountWarning" class="warning" role="alert">{{ warning || accountWarning }}</div>
        <div v-else-if="account && !boundJournal" class="warning" role="status">当前手账 · UID {{ account.uid }}</div>
        <section class="results" ref="results" :key="account?.uid" aria-label="搜索结果">
          <article v-for="(card, i) in visible" :key="card.key" :class="{ selected: selected?.key === card.key, clickable: tab === 'quick' }" @click="selectResult($event, card, page * pageSize + i)">
            <template v-for="(item, part) in card.parts ?? [card]" :key="item.key">
              <Islands v-if="item.kind === 'islands'" :explore="false" :result-id="item.id" :show-seeds="query.includes('种子')">
                <PinButton v-if="!part" :active="(card.parts ?? [card]).some(x => fixed.includes(x.key))" :name="card.name" @click="index = page * pageSize + i; toggleFixed(card)" />
              </Islands>
              <div v-else-if="item.offers" class="market-line">
                <ItemIcon v-if="!part" :item="item" />
                <Offers :item="item" :busy="contactBusy" :label="tab === 'quick' ? labelOf(item) : undefined" @copy="copyContact(item, $event)" />
                <PinButton v-if="!part" :active="(card.parts ?? [card]).some(x => fixed.includes(x.key))" :name="card.name" @click="index = page * pageSize + i; toggleFixed(card)" />
              </div>
              <div v-else class="row-head" :class="{ secondary: part }">
                <div class="entry">
                  <ItemIcon v-if="!part || item.kind === 'creatures' || item.kind === 'cooking'" :item="item" :value="valueOf(item)"
                    @badge="index = page * pageSize + i; record(item, $event, 'badge')" />
                  <ItemSummary :item="item" :secondary="!!part" :prefix="tab === 'quick' && item.kind !== 'hybrids' ? labelOf(item) : undefined" />
                </div>
                <button v-if="item.kind === 'hybrids'" class="soft" :aria-label="`查看${item.name}`" @click="activateResult(item)">查看</button>
                <MarkButtons v-if="item.max && !item.targets" :item="item" :value="valueOf(item)" @mark="index = page * pageSize + i; mark(item, $event)" />
                <PinButton v-if="!part" :active="(card.parts ?? [card]).some(x => fixed.includes(x.key))" :name="card.name" @click="index = page * pageSize + i; toggleFixed(card)" />
              </div>
              <FriendInfo v-if="item.friend" :friend="item.friend" :marks="marks" />
              <Achievement v-if="item.targets" :name="item.name" :targets="item.targets" :value="valueOf(item)" @mark="record(item, $event)" />
              <RecipeSlots v-if="item.kind === 'cooking'" :item="item" :star="valueOf(item)" @change="remember(item)" />
            </template>
          </article>
          <div v-if="!rows.length" class="empty">
            <template v-if="catalogStatus">
              <p>{{ catalogStatus }}</p>
              <button v-if="catalogStatus.includes('失败')" class="soft" @click="retryCatalog">重试</button>
            </template>
            <template v-else-if="quick && !shortcuts.length && filter === 'all'">
              <img src="/brand/hyg-favicon-48.webp" width="48" height="48" alt="" />
              <strong>点图钉固定常查条目</strong>
            </template>
            <template v-else-if="tab === 'market'">
              <p>{{ refreshing ? '正在获取最新行情…' : '本期暂无可显示的记录。' }}</p>
            </template>
            <template v-else>
              <p>{{ query.trim() ? '未找到匹配项' : '没有符合筛选条件的条目' }}</p>
              <button class="soft" @click="reset">清空搜索和筛选</button>
            </template>
          </div>
        </section>
        </template>
      </template>
    </div>
    <div v-if="message" role="status" class="toast">
      <CaptureResult v-if="message === lastCapture" :text="message" toast />
      <template v-else>{{ message }}</template>
    </div>
  </main>
</template>
