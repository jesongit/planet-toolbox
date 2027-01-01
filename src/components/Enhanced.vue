<script setup lang="ts">
import { computed, inject, nextTick, onMounted, onUnmounted, proxyRefs, ref, shallowRef, watch as observe } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { items, journalKey } from '../model'
import { gardenReading, gardenSnapshot, sameBag, saveGardenLevels, type GardenSnapshot } from '../garden-cache'
import { garden, inventoryDirectory, journal } from '../runtime-data'
import { inventoryRows, type InventoryRow } from '../enhanced-inventory'
import InventoryDialog from './InventoryDialog.vue'
import { encodeWebsiteJournal } from '../backup'
import { journalTrace } from '../journal-actions'
import { marketSchedule, useCheckWait } from '../enhanced-schedule'
import { enhancedNotices } from '../enhanced-notice'
import { panelHotkey, panelKeyIssue, useLocalPanel } from '../enhanced-panel'
import { confirmMasterPlayer, masterEnabled, switchMaster, type MasterAction } from '../enhanced-master'
import { useQqGroup } from '../qq-group'
import { useTracking } from './useTracking'
import type { ScanFrame } from '../enhanced-track'
import { useTrackingAccess } from './useTrackingAccess'
import { update } from '../updates'
import { syncPreview, type GameJournal, type SyncPreview } from '../enhanced-sync'
import type { GameRecord } from '../collection-extras'
import CollectionChanges from './CollectionChanges.vue'
import UploadHistory from './UploadHistory.vue'
import { recordUpload } from '../upload-history'
import { channels, history, readSettings, receiptsKey, relayMarket, uploads, type Channel, type World, type WorldReceipt, type Request } from '../enhanced-market'
import type { Marks, useJournal } from './useJournal'
import { journalProfileKey, playerWaitKey, selectJournalKey } from './journalAccounts'

const props = defineProps<{ gardenVisible:boolean; waitForPlayer:boolean; journalUid: string; resetting: boolean; marks: Marks; gameRecord?: GameRecord; canShare: boolean; deadline: number | null; applyGame: ReturnType<typeof useJournal>['applyGame'] }>()
const selectJournal = inject(selectJournalKey)!
const playerWait = inject(playerWaitKey)!
const journalProfile = inject(journalProfileKey)!
const notices = enhancedNotices(args => invoke('enhanced_notice', args))
const prefsKey = 'xingjian.toolbox.enhanced.v1'
const historyRevision = ref(0)
const prefs = ref(readSettings(null))
const choices = ref(readSettings(null))
const session = ref(0)
const playerUid = ref('')
const prompt = ref<HTMLDialogElement>()
const dialog = ref<HTMLDialogElement>()
const preview = shallowRef<SyncPreview>()
const switching = ref(false), saving = ref(false), reading = ref(false), checking = ref(false)
const inventory = shallowRef<{ rows:InventoryRow[]; message:string }>()
const inventoryBusy = ref(false)
const polling = shallowRef<{ id:number; log:ReturnType<typeof journalTrace>; joined:boolean }>()
const exporting = ref(false)
const status = ref(''), report = ref(''), host = ref(''), warning = ref('')
const labels = computed(() => (Object.keys(channels) as Channel[]).filter(k => prefs.value[k]).map(k => channels[k]))
const errors: Record<string,string> = {
  visiting: '请回到自己的星球后刷新', disabled: '已关闭增强辅助', missing: '未找到游戏', access: '无法只读访问游戏', multiple: '请只运行一个游戏客户端',
  busy: '正在读取', loading: '等待游戏加载', layout: '当前游戏版本的结构不匹配', incomplete: '本次读取不完整',
  profile: '无法确认玩家身份', world: '等待房主与场景一致', code: '请先在游戏打开我的星空码', changed: '数据有变化，请重试',
  invalid: '这批商品或报价未被接受', limited: '发布过于频繁，请稍后再试', conflict: '星笺已有不同报价',
  unavailable: '行情接口不可用，请检查 Bot 版本', network: '无法连接 Bot', timeout: '请求超时，请核对市场', unknown: '未确认发布结果，请核对市场', storage: '本机记录不可用',
  invalid_binding: '群绑定已失效，请重新绑定', account_changed: '游戏账号已变化，正在重新核对手账',
  journal_mismatch: '当前手账与游戏玩家不符，请等待切换完成后重试',
}
let disposed = false, restored = false
const qqDialog = ref<HTMLDialogElement>()
const botDialog = ref<HTMLDialogElement>()
const qq = proxyRefs(useQqGroup({
  session: () => valid(session.value) ? session.value : 0,
  deadline: () => playerUid.value && props.journalUid === playerUid.value ? props.deadline : null,
  marks: () => props.marks,
  gameRecord: () => props.gameRecord,
  canShare: () => props.canShare && !!playerUid.value && props.journalUid === playerUid.value,
  resetting: () => props.resetting,
  items,
  bind: args => invoke('enhanced_qq_bind', args),
  cancelBind: args => invoke('enhanced_qq_cancel', args),
  accounts: args => invoke('enhanced_qq_accounts', args),
  verify: args => invoke('enhanced_qq_status', args),
  preview: args => invoke('enhanced_qq_preview', args),
  sync: async args => {
    if (!await verifyPlayer(args.session, args.uid) || !canSend.value) throw 'account_changed'
    return invoke('enhanced_qq_sync', args)
  },
  notify: args => invoke('enhanced_qq_notify', args),
  show: notices.show,
}))
const playerReady = computed(() => !!playerUid.value && props.journalUid === playerUid.value)
const historyUid = computed(() => session.value && !playerReady.value ? '' : props.journalUid)
const canSend = computed(() => playerReady.value && props.canShare && props.journalUid === qq.binding?.uid)
observe(session, id => {
  // 启用到首次核实之间暂停录入。无论主动或自动关闭，均回到设置 UID。
  void selectJournal(id ? '' : undefined)
}, { flush:'sync' })
const access = proxyRefs(useTrackingAccess({
  account: () => qq.binding?.uid ?? '',
  offline: () => !!qq.binding?.offline,
  request: uid => invoke('enhanced_qq_access', { uid }),
  invalid: qq.invalid,
  show: notices.show,
  revoked: () => track.turnOff(true),
  // 启动时两项验证可先后完成。手动开启后才首次获权则仍须用户主动开启追踪。
  granted: () => { if (!restored && (session.value || switching.value)) track.turnOff(false) },
}))
function bindingRejected(uid:string, reason:string) {
  if (reason === 'tracking_refresh') access.rejected(reason)
  else if (uid === qq.binding?.uid) qq.invalid(reason)
}
// 完整快照仅限当前会话，独立保存本人等级。
const gardenCache = shallowRef<GardenSnapshot>()
const gardenSession = computed(() => playerReady.value && !props.resetting ? session.value : 0)
const gardenPending = computed(() => !!polling.value)
observe([session,playerUid,()=>props.journalUid,()=>props.resetting],()=>{
  gardenCache.value=undefined
},{flush:'sync'})
defineExpose({ bindingRejected, session, readGarden, gardenCache, gardenSession, gardenPending })

function cacheGarden(next:GardenSnapshot,log:ReturnType<typeof journalTrace>) {
  if (!valid(next.session) || next.session!==gardenSession.value || next.uid!==playerUid.value) return
  try {
    if (saveGardenLevels(next,garden.land.length)) log('enhanced_fruit_levels_saved')
    delete next.levelSaveFailed
  } catch {
    next.levelSaveFailed=true
    log('enhanced_fruit_storage')
  }
  gardenCache.value=next
}

function acceptGarden(id:number, player:string, data:unknown, visiting?:boolean) {
  if (!valid(id) || id!==gardenSession.value || player!==playerUid.value) return
  const log=journalTrace()
  const old=gardenCache.value
  const changedScene=old && visiting!==undefined && !!old.field.visiting!==visiting
  try {
    if (!data) throw 'incomplete'
    const next=gardenSnapshot(old,id,player,gardenReading(data,player),garden.land.length)
    if (visiting!==undefined && !!next.field.visiting!==visiting) throw 'changed'
    if (next===old) return
    cacheGarden(next,log)
    log('enhanced_fruit_background')
  } catch {
    // 拜访、回岛时不能跨场景沿用原图。
    if (changedScene) gardenCache.value=undefined
    log('enhanced_fruit_skipped')
  }
}
const panel = proxyRefs(useLocalPanel({
  account: () => qq.binding?.uid ?? '',
  authorized: () => access.allowed, currentAccess: access.current, rejected: access.rejected, invalid: qq.invalid,
  session: () => valid(session.value) ? session.value : 0,
  items, show: notices.show, schedule: panelSchedule,
}))
const track = proxyRefs(useTracking({
  panel,
  offer: args => invoke('enhanced_qq_have', args),
  items, show: notices.show, notify: qq.notify, notifyError: qq.notifyError, failure,
  account: () => qq.binding?.uid ?? '',
  player: () => playerUid.value,
  authorized: () => access.allowed, currentAccess: access.current, rejected: access.rejected,
  session: () => valid(session.value) ? session.value : 0,
  schedule: refreshWorld => panel.open && !refreshWorld ? watch.retime(true) : schedule(0),
  banner: (session, message) => invoke('tracking_banner', { session, message }),
  read: (session, draw, helpOnly, collectHelp) => {
    const frame = invoke<ScanFrame>('enhanced_track', { session, panel:draw, helpOnly, collectHelp })
    return draw ? panel.deliver(frame) : frame
  },
}))
observe(() => qq.comparison, draft => {
  if (draft) botDialog.value?.showModal()
  else botDialog.value?.close()
}, { flush: 'post' })
observe(() => qq.draft, draft => {
  if (draft) qqDialog.value?.showModal()
  else qqDialog.value?.close()
}, { flush: 'post' })
let stopDue: (() => void) | undefined
let starting = true
async function startBinding() {
  try {
    await qq.start()
    await restoreMaster()
  } finally {
    starting = false
    if (props.waitForPlayer && !disposed && !session.value) void selectJournal()
  }
}
onMounted(async () => {
  if (!isTauri()) return
  void startBinding()
  try {
    const stop = await listen<number>('fertilizer-due', e => { void qq.due(e.payload) })
    if (disposed) stop()
    else stopDue = stop
  } catch { if (!disposed) qq.listenerFailed() }
})
let syncLog = journalTrace(), switchLog = journalTrace()
async function restoreMaster() {
  const initial = qq.verified()
  if (disposed || !initial || qq.draft || session.value || switching.value) return
  switchLog = journalTrace()
  switchLog('enhanced_master_load')
  try {
    if (!masterEnabled(initial)) return switchLog('enhanced_master_off')
  } catch {
    switchLog('enhanced_master_read_failed')
    status.value = '读取总开关设置失败，已保持关闭'
    notices.show(switchLog, 'enhanced', status.value)
    return
  }
  await setEnabled('restore')
}
const identityOnly = () => !!playerUid.value && !labels.value.length && !track.active
let identityTimer: ReturnType<typeof setTimeout> | undefined
let lastPlayer = ''
// 与行情和追踪共用已有的身份核对。长扫描间隔、等待确认或行情退避时仍能发现换号。
function armIdentityCheck(id: number, player: string) {
  clearTimeout(identityTimer)
  if (valid(id) && player) identityTimer = setTimeout(() => void verifyPlayer(id, player), 5500)
}
const probes = ref(0)
const waitForChecks = useCheckWait(() => !!polling.value || track.scanning || probes.value > 0)
async function sameWorld(idle = false) {
  const id = session.value, player = playerUid.value
  probes.value++
  try {
    const same = await invoke<boolean>('enhanced_watch', { session:id, identityOnly:idle, ...(idle && {expectedPlayer:player}) })
    if (!valid(id) || player !== playerUid.value) return false
    if (same) armIdentityCheck(id, player)
    return same
  } finally { probes.value-- }
}
async function verifyPlayer(id: number, player: string, rescan = true) {
  if (!valid(id) || playerUid.value !== player) return false
  if (await sameWorld(true).catch(() => false)) return true
  if (valid(id) && playerUid.value === player) {
    journalTrace()('enhanced_account_changed')
    pausePlayer()
    if (rescan) schedule(0)
  }
  return false
}
const watch = marketSchedule(
  idle => track.active && !track.hasWorld() ? Promise.resolve(false) : sameWorld(idle),
  reason => poll(reason),
  () => !valid(session.value) || !!polling.value || checking.value || reading.value || exporting.value || !!preview.value || props.resetting || track.scanning,
  () => journalTrace()('enhanced_watch_stable'),
  () => track.period,
  track.scan,
  track.alignScan,
  delay => track.retryDelay(playerUid.value ? delay : Math.min(delay, 5000)),
  identityOnly,
  () => props.gardenVisible,
)
function disable() {
  clearTimeout(identityTimer)
  lastPlayer = ''
  restored = false
  playerUid.value = ''
  watch.stop()
  track.reset()
  prompt.value?.close()
  dialog.value?.close()
  preview.value = undefined
  status.value = host.value = report.value = ''
  if (!session.value) return
  session.value = 0
  void invoke('enhanced_switch', { enabled:false }).catch(() => journalTrace()('enhanced_failed'))
}
observe(() => qq.binding?.uid, (uid, old) => {
  if (old) disable()
  if (uid && !starting) void nextTick(restoreMaster)
}, { flush: 'sync' })
observe(() => access.allowed, () => {
  if (session.value && track.settings.enabled) schedule(0)
}, { flush: 'sync' })
try { prefs.value = readSettings(localStorage.getItem(prefsKey)) }
catch { warning.value = '读取上传设置失败，已暂停自动上传'; prefs.value = { crops:false, shop:false, consignments:false } }

function failure(e: unknown, log: ReturnType<typeof journalTrace>) {
  const code = typeof e === 'string' && Object.hasOwn(errors,e) ? e : 'failed'
  log(`enhanced_${code}`)
  if (e === 'account_changed') {
    pausePlayer()
    schedule(0)
  }
  if (qq.invalid(e)) {
    disable()
    notices.show(log, 'enhanced', qq.status = errors[String(e)] ?? errors.invalid_binding)
  }
  return errors[code] ?? (e instanceof Error ? e.message : '操作失败，请稍后重试')
}
function schedule(delay: number) {
  if (!session.value || disposed) watch.stop()
  else watch.start(delay)
}
function panelSchedule(opening: boolean) {
  if (disposed || !valid(session.value)) watch.stop()
  else if (identityOnly()) schedule(0)
  else if (opening && !track.monitoring) schedule(0)
  else watch.retime(opening)
}
function preference(key: Channel) {
  if (!session.value || switching.value) return
  const log = journalTrace()
  const next = { ...prefs.value, [key]: !prefs.value[key] }
  try {
    localStorage.setItem(prefsKey, JSON.stringify(next))
    prefs.value = next
    warning.value = ''
    notices.show(log, 'enhanced', channels[key] + (next[key] ? '自动上传已开启' : '自动上传已关闭'))
    log('enhanced_preferences')
    if (next[key] || !labels.value.length) schedule(0)
  } catch {
    warning.value = failure('storage', log)
    notices.show(log, 'enhanced', '上传设置未保存\n' + warning.value)
  }
}
function toggle() {
  switchLog = journalTrace()
  if (session.value) return setEnabled('disable')
  choices.value = {...prefs.value}
  switchLog('enhanced_prompt')
  prompt.value?.showModal()
}
function cancelPrompt() {
  prompt.value?.close()
  notices.show(switchLog, 'enhanced', '已取消开启')
  switchLog('enhanced_cancelled')
}
async function setEnabled(action: MasterAction) {
  const enabled = action !== 'disable'
  const restoring = action === 'restore'
  restored = restoring
  switchLog(restoring ? 'enhanced_master_restore' : enabled ? 'enhanced_master_enable' : 'enhanced_master_disable')
  prompt.value?.close()
  switching.value = true
  watch.stop()
  try {
    const uid = qq.binding?.uid ?? ''
    if (enabled && (!uid || qq.verified() !== uid)) throw 'invalid_binding'
    if (action === 'enable' && (Object.keys(channels) as Channel[]).some(k => choices.value[k] !== prefs.value[k])) {
      try { localStorage.setItem(prefsKey, JSON.stringify(choices.value)) }
      catch { throw 'storage' }
      prefs.value = {...choices.value}
      warning.value = ''
      switchLog('enhanced_preferences')
    }
    const { id, saved } = await switchMaster(action, uid, () => !disposed && qq.verified() === uid,
      on => invoke<number>('enhanced_switch', { enabled:on, uid, manual:on && action === 'enable' }))
    // 自动恢复已随绑定发起启动检查。手动开启先暂停旧权限，普通功能无需等 Bot 回复。
    if (action === 'enable') void access.checkOnEnable()
    playerUid.value = ''
    clearTimeout(identityTimer)
    lastPlayer = ''
    session.value = id
    status.value = report.value = host.value = ''
    notices.reset()
    if (!saved) {
      switchLog('enhanced_master_write_failed')
      status.value = (enabled ? '本次已开启' : '本次已关闭') + '，总开关设置未保存，重启后请核对'
    } else switchLog(restoring ? 'enhanced_master_restored' : 'enhanced_master_saved')
    if (enabled) {
      switchLog('enhanced_master_pending')
      notices.show(switchLog, 'enhanced', status.value || '增强辅助已开启，等待确认登录玩家')
      schedule(0)
      return
    }
    notices.show(switchLog, 'enhanced', status.value || '已关闭，停止读取游戏内存')
    switchLog('enhanced_disabled')
    track.reset()
  } catch (e) {
    restored = false
    if (!enabled) disable()
    status.value = failure(e, switchLog)
    notices.show(switchLog, 'enhanced', (restoring ? '自动恢复失败\n' : '切换失败\n') + status.value)
  }
  finally { switching.value = false }
}
function valid(id: number): boolean {
  return !!id && !disposed && !switching.value && session.value === id && !update.installing && !!qq.verified()
}
function pausePlayer() {
  if (!playerUid.value) return
  clearTimeout(identityTimer)
  if (preview.value && !saving.value) {
    preview.value = undefined
    dialog.value?.close()
    syncLog('enhanced_cancelled')
    notices.show(syncLog, 'sync', '游戏账号待核实，已取消预览')
  }
  playerUid.value = ''
  host.value = report.value = status.value = ''
  track.reset()
  void selectJournal('')
}
async function acceptPlayer(id: number, player: string) {
  if (!valid(id)) throw 'disabled'
  confirmMasterPlayer(qq.verified(), player)
  armIdentityCheck(id, player)
  if (playerUid.value === player) return
  const changed = !!lastPlayer && lastPlayer !== player
  if (changed) {
    switchLog = journalTrace()
    switchLog('enhanced_master_switch')
    host.value = report.value = status.value = ''
    track.reset()
  }
  lastPlayer = playerUid.value = player
  const loaded = await selectJournal(player, () => verifyPlayer(id, player))
  if (!valid(id) || playerUid.value !== player) throw 'disabled'
  if (!loaded) throw 'storage'
  switchLog('enhanced_master_player')
  const message = changed ? '已切换手账 · UID ' + player : restored ? '已恢复上次设置，增强辅助已开启' : '已开启'
  notices.show(switchLog, 'enhanced', message + '\n' + (labels.value.length ? '自动上传 ' + labels.value.join('、') : '自动上传已关闭'))
  switchLog('enhanced_ready')
}
async function syncWebsite() {
  const id = session.value, uid = playerUid.value, marks = props.marks
  if (!valid(id) || !playerReady.value || exporting.value || props.resetting) return
  exporting.value = true
  const log = journalTrace()
  log('enhanced_site_start')
  notices.show(log, 'sync', '正在准备网站手账', true)
  let message: string
  try {
    const token = await encodeWebsiteJournal(marks)
    if (!token) throw 'empty'
    if (!await verifyPlayer(id,uid) || props.journalUid !== uid || props.marks !== marks || props.resetting) throw 'stale'
    log('enhanced_site_open')
    await invoke('open_journal_import', {token})
    log('enhanced_site_requested')
    message = '请在浏览器确认导入，合并到网站本机手账'
  } catch (e) {
    const code = e === 'empty' || e === 'stale' || e === 'browser' ? e : 'invalid'
    log(`enhanced_site_${code}`)
    message = { empty:'没有可同步到网站的图鉴标记', stale:'手账已变化，请重新同步',
      browser:'无法打开默认浏览器，请检查浏览器设置', invalid:'网站手账生成失败，请核对本机数据' }[code]
  } finally { exporting.value = false }
  if (valid(id) && uid === playerUid.value) status.value = message
  notices.show(log,'sync',message)
}
async function readyToRead(feature: 'sync' | 'market' | 'inventory', log: ReturnType<typeof journalTrace>, current: () => boolean) {
  const wait = waitForChecks(current)
  if (!wait) return true
  log(`enhanced_${feature}_wait`)
  const message = '正在等待本轮后台检查结束…'
  const output = feature === 'market' ? report : status
  if (feature === 'inventory' && inventory.value) inventory.value = { rows:[], message }
  else output.value = message
  notices.show(log, feature, message, true)
  const result = await wait
  if (output.value === message) output.value = ''
  if (result === 'cancelled' || !current()) {
    if (feature === 'inventory') {
      log('enhanced_inventory_cancelled')
      if (!disposed) notices.show(log, feature, '已取消读取')
      return false
    }
    log('enhanced_cancelled')
    if (valid(session.value)) notices.show(log, feature, '状态已变化，已取消' + (feature === 'sync' ? '同步' : '检查'))
    return false
  }
  if (result === 'timeout') {
    log(`enhanced_${feature}_wait_timeout`)
    const message = '等待后台检查超时，请重试'
    if (feature === 'inventory') inventory.value = { rows:[], message }
    else output.value = message
    notices.show(log, feature, message)
    return false
  }
  log(`enhanced_${feature}_resumed`)
  return true
}
observe([session, playerUid, playerReady, () => props.resetting, () => update.installing], () => {
  inventory.value = undefined
}, { flush:'sync' })

async function readGarden(expectedPlayer:string, field:boolean, log:ReturnType<typeof journalTrace>, live:() => boolean) {
  const id = session.value
  const current = () => live() && valid(id) && !props.resetting && playerReady.value && playerUid.value === expectedPlayer
  if (!current()) throw 'cancelled'
  if (reading.value || checking.value || preview.value || exporting.value || qq.comparing || qq.sending) throw 'busy'
  reading.value = true
  try {
    const wait = waitForChecks(current)
    if (wait) {
      log('enhanced_fruit_wait')
      notices.show(log, 'fruit', '等待后台检查结束', true)
      const result = await wait
      if (result === 'timeout') throw 'wait_timeout'
      if (result === 'cancelled' || !current()) throw 'cancelled'
    }
    log(field ? 'enhanced_fruit_field' : 'enhanced_fruit_bag')
    const data = await invoke<{player:string;items:unknown;field?:unknown}>('enhanced_inventory',{session:id,expectedPlayer,field})
    if (!current()) throw 'cancelled'
    if (field) {
      const next=gardenSnapshot(gardenCache.value,id,expectedPlayer,gardenReading(data,expectedPlayer),garden.land.length)
      cacheGarden(next,log)
      return next
    }
    const rows = inventoryRows(data,expectedPlayer,inventoryDirectory)
    const bag=new Map(rows.map(row => [row.id,row.count]))
    if (gardenCache.value && !sameBag(gardenCache.value.bag,bag)) gardenCache.value=undefined
    return {bag,field:data.field}
  } catch (e) {
    if (!current() || e === 'cancelled') throw 'cancelled'
    if (e === 'wait_timeout' || e === 'visiting') throw e
    throw Error(failure(e,log))
  } finally { reading.value = false }
}

async function readInventory() {
  const id = session.value, expectedPlayer = playerUid.value
  const current = () => !!inventory.value && valid(id) && !props.resetting && playerReady.value && playerUid.value === expectedPlayer
  if (!valid(id) || !playerReady.value || reading.value || checking.value || preview.value || exporting.value || props.resetting || qq.comparing || qq.sending) return
  const log = journalTrace()
  log(inventory.value ? 'enhanced_inventory_refresh' : 'enhanced_inventory_open')
  reading.value = inventoryBusy.value = true
  const message = '正在读取背包…'
  inventory.value = { rows:[], message }
  try {
    if (!await readyToRead('inventory', log, current)) return
    if (!current()) throw 'disabled'
    inventory.value = { rows:[], message }
    log('enhanced_inventory_read')
    notices.show(log, 'inventory', message, true)
    const data = await invoke('enhanced_inventory', { session:id, expectedPlayer })
    if (!current()) throw 'disabled'
    const rows = inventoryRows(data, expectedPlayer, inventoryDirectory)
    if (rows.some(row => !row.name)) log('enhanced_inventory_unlabeled')
    inventory.value = { rows, message:'' }
    log('enhanced_inventory_loaded')
    notices.show(log, 'inventory', '已读取 ' + rows.length + ' 种物品')
  } catch (e) {
    if (!current()) {
      log('enhanced_inventory_cancelled')
      if (!disposed) notices.show(log, 'inventory', '已取消读取')
      return
    }
    const message = failure(e, log)
    if (current()) inventory.value = { rows:[], message }
    log('enhanced_inventory_failed')
    notices.show(log, 'inventory', '读取未完成\n' + message)
  } finally {
    reading.value = inventoryBusy.value = false
  }
}

async function sync() {
  const id = session.value
  if (!valid(id) || reading.value || checking.value || preview.value || exporting.value || props.resetting || qq.comparing || qq.sending) return
  reading.value = true
  syncLog = journalTrace()
  syncLog('enhanced_sync')
  const expectedPlayer = playerUid.value
  if (!playerReady.value) {
    reading.value = false
    status.value = failure('journal_mismatch', syncLog)
    return notices.show(syncLog, 'sync', status.value)
  }
  try {
    const current = () => valid(id) && !props.resetting && playerReady.value && playerUid.value === expectedPlayer
    if (!await readyToRead('sync', syncLog, current)) return
    status.value = '正在读取个人信息和手账…'
    notices.show(syncLog, 'sync', status.value, true)
    const game = await invoke<GameJournal>('enhanced_read', { session:id, sync:true, tracking:false, market:false, expectedPlayer })
    if (!valid(id)) throw 'disabled'
    if (game.profile.uid !== expectedPlayer || playerUid.value !== expectedPlayer || !playerReady.value) throw 'account_changed'
    const before = journalProfile()
    if (!before) throw 'storage'
    if (before.uid !== expectedPlayer) throw 'journal_mismatch'
    syncLog(game.visiting ? 'enhanced_sync_visit' : 'enhanced_sync_home')
    preview.value = syncPreview(game, before, props.marks, items, journal.codexAliases, journalKey, props.gameRecord)
    status.value = ''
    syncLog(preview.value.extras.score === undefined ? 'enhanced_score_missing' : 'enhanced_score_verified')
    syncLog(preview.value.extras.missing.length ? 'enhanced_groups_missing' : 'enhanced_groups_verified')
    syncLog(preview.value.extras.outfitSize ? 'enhanced_scope_verified' : 'enhanced_scope_missing')
    syncLog('enhanced_preview', preview.value.counts)
    await nextTick()
    dialog.value?.showModal()
    const draft = preview.value
    const count = draft.total
    const summary = [`已核实 ${draft.counts.verified + draft.extras.verified} 项`, draft.lowered && '降级 ' + draft.lowered,
      draft.cleared && '清除 ' + draft.cleared, draft.skipped.length && '未确认 ' + draft.skipped.length].filter(Boolean).join(' · ')
    notices.show(syncLog, 'sync', (draft.visiting ? '本人手账 · ' : '') + (count ? `${count} 项变更，等待确认` : '无变更') + '\n' + summary +
      (draft.extras.score === undefined ? ' · 收藏值未读到' : ''))
  } catch (e) {
    if (valid(id)) {
      status.value = failure(e,syncLog)
      notices.show(syncLog, 'sync', '读取未完成\n' + status.value)
    } else syncLog('enhanced_cancelled')
  }
  finally { reading.value = false }
}
function cancel() {
  if (saving.value) return
  preview.value = undefined
  dialog.value?.close()
  status.value = '已取消，未写入'
  notices.show(syncLog, 'sync', status.value)
  syncLog('enhanced_cancelled')
}
async function save() {
  const draft = preview.value, id = session.value
  if (!draft || saving.value || !valid(id)) return
  saving.value = true
  syncLog('enhanced_confirm')
  notices.show(syncLog, 'sync', '正在保存到本机', true)
  try {
    if (!await sameWorld(true)) throw 'account_changed'
    await props.applyGame(draft, () => valid(id) && playerReady.value && playerUid.value === draft.profile.uid)
    status.value = `已同步 ${draft.total} 项` + (draft.extras.score === undefined ? '，保留原收藏值' : '，万象收藏值 ' + draft.extras.score)
    notices.show(syncLog, 'sync', '已保存到本机\n' + status.value)
    syncLog('enhanced_saved')
  } catch (e) {
    status.value = failure(e,syncLog)
    notices.show(syncLog, 'sync', '未能保存\n' + status.value)
  }
  finally { saving.value = false; preview.value = undefined; dialog.value?.close() }
}

async function checkNow() {
  const id = session.value, player = playerUid.value
  const current = () => valid(id) && !props.resetting && !!labels.value.length && playerUid.value === player
  if (!current() || checking.value || reading.value || preview.value) return
  checking.value = true
  // 已在检查行情时直接显示该轮结果，不重启采集或重复发送。
  if (polling.value?.id === id) {
    polling.value.joined = true
    polling.value.log('enhanced_read_manual')
    notices.show(polling.value.log, 'market', '正在检查行情', true)
    return
  }
  try {
    const log = journalTrace()
    if (await readyToRead('market', log, current)) await watch.manual(() => poll('manual', log))
  } finally { checking.value = false }
}
async function poll(reason: 'manual' | 'start' | 'switch' | 'timer' | 'retry', log = journalTrace()) {
  const id = session.value
  if (!valid(id) || polling.value || reading.value || preview.value || props.resetting) return false
  let captured = false, verified = false
  let historyIssue = ''
  const task = { id, log, joined:false }
  polling.value = task
  log('enhanced_poll')
  log(`enhanced_read_${reason}`)
  if (checking.value) notices.show(log, 'market', '正在检查行情', true)
  const current = () => valid(id) && !identityOnly()
  try {
    // 定时、手动和重试的整轮读取没有经过轻量探测。仅在确认仍是同一地图后允许短时保留旧帧。
    let switched = reason === 'switch'
    if (switched && playerUid.value) await verifyPlayer(id, playerUid.value, false)
    if (!valid(id)) throw 'disabled'
    if (!switched && panel.open && track.hasWorld()) {
      verified = await sameWorld().catch(() => false)
      if (!current()) throw 'disabled'
      switched = !verified
    }
    if (switched && track.active) {
      await track.leaveWorld(log)
      if (!current()) throw 'disabled'
    }
    const tracking = track.usesTracking && access.current()
    const help = track.assisting
    if (!tracking && !help && !labels.value.length) {
      // 不请求行情。与本轮玩家核实一起接收本人的培育数据。
      const { playerUid, garden:sample } = await invoke<{playerUid:string;garden?:unknown}>('enhanced_read',
        {session:id,sync:false,tracking:false,market:false,identityOnly:true})
      await acceptPlayer(id, playerUid)
      acceptGarden(id, playerUid, sample)
      if (!identityOnly()) schedule(0)
      log('enhanced_done')
      return true
    }
    const {garden:sample,...world} = await invoke<World & {garden?:unknown}>('enhanced_read',{session:id,sync:false,tracking,help,market:!!labels.value.length})
    if (!valid(id)) throw 'disabled'
    if (world.visiting !== (world.profile.uid !== world.playerUid)) throw 'profile'
    await acceptPlayer(id, world.playerUid)
    acceptGarden(id, world.playerUid, sample, world.visiting)
    if (identityOnly()) { log('enhanced_done'); return true }
    captured = true
    const { profile, visiting, gather } = world
    const samePlayer = () => current() && world.playerUid === playerUid.value
    log(visiting ? 'enhanced_visit' : 'enhanced_home')
    if ((tracking || help) && tracking === track.usesTracking && help === track.assisting)
      await track.scan(visiting ? { uid:profile.uid } : profile, switched)
    if (!current()) throw 'disabled'
    if (!labels.value.length) {
      log('enhanced_done')
      return true
    }
    const { marketItem } = await import('../market-directory')
    if (!samePlayer() || !labels.value.length) throw 'disabled'
    const now = Date.now()
    const cache = history(localStorage.getItem(receiptsKey),now)
    const { body, todo, goods, skippedCommon, entries, available } = uploads(world,items,marketItem,now,cache,prefs.value,qq.verified())
    if (skippedCommon) log(goods.length ? 'enhanced_shop_filtered' : 'enhanced_shop_common')
    host.value = [visiting ? '拜访' : '本岛', profile.nick, profile.uid, !visiting && profile.starCode,
      visiting && gather !== null ? (gather ? '采集已开' : '采集未开') : ''].filter(Boolean).join(' · ')
    const info = [prefs.value.crops && (world.prices ? '菜价 ' + entries.length : '菜价未读到'),
      prefs.value.shop && '商品 ' + goods.length, prefs.value.consignments && ('在售 ' + (available ?? '未读到'))].filter(Boolean)
    const confirmed: Request[] = []
    const failures: string[] = []
    if (todo.length) {
      if (!reading.value && !preview.value) notices.startUpload(log, world, checking.value)
      const results = await relayMarket(cache, todo, () => {
        log('enhanced_world_relay')
        return invoke<WorldReceipt[]>('enhanced_publish',{session:id, body})
      }, replies => {
        if (recordUpload(world, now, todo, replies, marketItem, log)) historyRevision.value++
        else historyIssue = '本次上传记录未保存'
      })
      // 旧账号的回执照常归档，但不能用它的错误处理当前账号或绑定。
      if (!samePlayer()) { log('enhanced_cancelled'); return false }
      todo.forEach(({request},i) => {
        log(`enhanced_${request.channel}`)
        const outcome = results[i]
        if ('error' in outcome) {
          const channel = request.channel === 'sold' ? '寄售售罄' : channels[request.channel]
          failures.push(channel + ' · ' + failure(outcome.error,log))
          return
        }
        confirmed.push(request)
        log('enhanced_received')
      })
    }
    if (!samePlayer()) { log('enhanced_cancelled'); return false }
    const sent = confirmed.length
    const missing = [
      prefs.value.crops && !world.prices && '菜价未读到',
      prefs.value.consignments && !world.slots && '寄售架未读到',
    ].filter((x): x is string => !!x)
    notices.finish(log, { world, manual:checking.value, confirmed, failures, missing, historyIssue,
      onlyCommon:skippedCommon > 0 && !goods.length })
    report.value = [...info, sent ? (failures.length ? '部分已确认' : '上传已确认') : failures.length ? '' : '无新增上传', ...failures, historyIssue].filter(Boolean).join(' · ')
    log(failures.length ? 'enhanced_failed' : sent ? 'enhanced_done' : 'enhanced_unchanged')
  } catch (e) {
    if (!valid(id)) { log('enhanced_cancelled'); return false }
    if (access.rejected(e)) { log('enhanced_cancelled'); return false }
    if (!captured && playerUid.value) await verifyPlayer(id, playerUid.value, false)
    if (!valid(id)) { log('enhanced_cancelled'); return false }
    if (!captured && !playerUid.value) playerWait(e)
    const message = [failure(e,log), historyIssue].filter(Boolean).join(' · ')
    if (!captured && !playerUid.value && valid(id) && !['missing','access','busy','multiple','account_changed'].includes(String(e))) {
      // 行情尚未就绪时先确认玩家，避免整份手账随行情退避。
      try {
        log('enhanced_identity_fallback')
        const identity = await invoke<{playerUid:string;garden?:unknown}>('enhanced_read',
          {session:id,sync:false,tracking:false,market:false,identityOnly:true})
        await acceptPlayer(id, identity.playerUid)
        acceptGarden(id, identity.playerUid, identity.garden)
      } catch (error) {
        if (valid(id)) {
          if (!playerUid.value) playerWait(error)
          failure(error, log)
        }
      }
    }
    if (current()) {
      const trackingFailure = track.active && !captured
      const retained = trackingFailure && await track.worldFailed(log, e, message, verified)
      if (!current()) { log('enhanced_cancelled'); return false }
      report.value = message
      if (!retained) host.value = ''
      if (!trackingFailure || (checking.value && retained)) notices.failed(log, message, checking.value)
    }
  } finally {
    polling.value = undefined
    if (task.joined) checking.value = false
  }
  return captured
}
onUnmounted(() => {
  disposed = true
  clearTimeout(identityTimer)
  stopDue?.()
  watch.stop()
  if (session.value) void invoke('enhanced_switch',{enabled:false}).catch(() => {})
})
</script>
<template>
  <section aria-label="增强辅助">
    <div class="panel">
      <div class="binding">
        <span v-if="qq.binding">Bot UID {{ qq.binding.uid }}</span>
        <button class="soft" :disabled="switching || resetting || reading || qq.comparing || qq.sending" @click="qq.open">
          {{ qq.binding ? '重新绑定 QQ 群' : '绑定 QQ 群' }}
        </button>
      </div>
      <p v-if="qq.status" class="qq-status" role="status">{{ qq.status }}</p>
      <template v-if="qq.binding">
        <p v-if="qq.binding.offline" role="status">离线验证有效至 {{ new Date(qq.binding.until).toLocaleString('zh-CN', {hour12:false}) }}</p>
        <button class="toggle" role="switch" :aria-checked="!!session" :disabled="switching || !isTauri() || saving || exporting || qq.sending" @click="toggle">增强辅助总开关<span /></button>
        <div class="sync-buttons">
          <button class="primary" :disabled="!session || !playerReady || reading || exporting || checking || switching || resetting || qq.comparing || qq.sending" @click="sync">{{ reading && !inventoryBusy ? '同步中…' : '从游戏中同步到工具箱' }}</button>
          <button class="soft" :disabled="!session || !canSend || reading || exporting || switching || resetting || qq.comparing || qq.sending" @click="qq.compare">{{ qq.comparing ? '正在对比…' : '同步到 Bot' }}</button>
          <button class="soft" :disabled="!session || !playerReady || reading || exporting || switching || resetting || qq.comparing || qq.sending"
            title="在默认浏览器预览并导入图鉴进度，不上传云端备份" @click="syncWebsite">{{ exporting ? '正在准备…' : '同步到网站' }}</button>
        </div>
        <button class="soft" :disabled="!session || !playerReady || reading || exporting || checking || switching || resetting || qq.comparing || qq.sending" @click="readInventory">查看背包</button>
        <InventoryDialog v-if="inventory" :rows="inventory.rows" :message="inventory.message" :busy="inventoryBusy"
          @close="inventory = undefined" @refresh="readInventory" />
        <p v-if="playerReady && !canSend" role="status">手账 UID {{ playerUid }} · 不同步到 Bot</p>
        <p v-if="status" role="status">{{ status }}</p>
        <button class="toggle" role="switch" :disabled="!session || switching || !qq.listening"
          :aria-checked="!!session && qq.listening && qq.binding.fertilizer" @click="qq.toggle">QQ 群肥料提醒<span /></button>
        <p v-if="!qq.listening" role="alert">群提醒服务连接失败，请重启工具箱</p>
        <button v-for="(label,key) in channels" :key="key" class="toggle" role="switch" :disabled="!session || switching"
          :aria-checked="!!session && prefs[key]" @click="preference(key)">自动上传{{ label }}<span /></button>
        <p v-if="warning" role="alert">{{ warning }}</p>
        <div class="binding">
          <button v-if="session && labels.length" class="soft" :disabled="checking || reading || resetting || switching" @click="checkNow">{{ checking ? '核对中…' : '立即检查行情' }}</button>
          <UploadHistory :key="historyUid" :uid="historyUid" :revision="historyRevision" :show="notices.show" />
        </div>
        <template v-if="session && labels.length">
          <p v-if="host">{{ host }}</p>
          <p v-if="report" role="status">{{ report }}</p>
        </template>
        <button class="toggle" role="switch" :disabled="!session || switching" :aria-checked="!!session && track.settings.help"
          title="Bot 匹配本群登记后，会 @ 需要的人，附房主昵称、UID、可用的星空码和生物方位"
          @click="track.set({ help: !track.settings.help })">图鉴帮助<span /></button>
        <p v-if="session && track.helpStatus" role="status">{{ track.helpStatus }}</p>
        <button v-if="access.allowed" class="toggle" role="switch" :disabled="!session || switching" :aria-checked="!!session && track.settings.enabled"
          @click="track.set({ enabled: !track.settings.enabled })">生物追踪<span /></button>
        <label v-if="session && track.monitoring" class="interval">扫描间隔<span><input type="number" min="1" max="3600" step="1" :value="track.settings.interval"
          :disabled="switching" @change="track.editInterval" /> 秒</span></label>
        <button v-if="session && (track.assisting || track.monitoring)" class="toggle" role="switch" :disabled="switching" :aria-checked="track.settings.skipSelf"
          title="自己的星球不向群里播报或发送图鉴帮助" @click="track.set({ skipSelf: !track.settings.skipSelf })">不播报自己<span /></button>
        <template v-if="session && track.monitoring">
          <button class="toggle" role="switch" :disabled="switching" :aria-checked="track.settings.rainbow"
            @click="track.set({ rainbow: !track.settings.rainbow })">焕彩提醒（群）<span /></button>
          <button class="toggle" role="switch" :disabled="switching" :aria-checked="track.settings.gold"
            @click="track.set({ gold: !track.settings.gold })">金色提醒（群）<span /></button>
        </template>
        <p v-if="(access.allowed || track.assisting) && track.status" role="status">{{ track.status }}</p>
        <template v-if="access.allowed && panel.available">
          <button class="toggle" role="switch" aria-label="插件窗口" :disabled="!session || switching || panel.busy"
            :aria-keyshortcuts="panelHotkey === 'ready' ? 'Alt+M' : undefined"
            :aria-checked="panel.open" @click="panel.toggle()">
            插件窗口<kbd :class="{ danger: panelKeyIssue }">Alt+M{{ panelKeyIssue && ' · ' + panelKeyIssue }}</kbd><span />
          </button>
          <template v-if="session && panel.open">
            <label class="interval">窗口刷新间隔<span><input type="number" min="0.2" max="60" step="0.1"
              :value="panel.settings.interval" :disabled="switching || panel.busy" @change="panel.edit($event,'interval')" /> 秒</span></label>
            <button class="toggle" role="switch" :disabled="switching || panel.busy" :aria-checked="panel.settings.pinned"
              @click="panel.set({pinned: !panel.settings.pinned})">窗口置顶<span /></button>
            <label class="interval">窗口透明度<span><input type="number" min="50" max="100" step="1"
              :value="panel.settings.opacity" :disabled="switching || panel.busy" @change="panel.edit($event,'opacity')" /> %</span></label>
          </template>
          <p v-if="panel.status" role="status">{{ panel.status }}</p>
        </template>
      </template>
    </div>
    <dialog ref="qqDialog" aria-labelledby="qq-title" @cancel.prevent="qq.cancel">
      <template v-if="qq.draft">
        <strong id="qq-title">绑定 QQ 群</strong>
        <template v-if="!qq.command">
          <p>向群机器人（bot.posase.net）提交 UID {{ qq.draft.uid }} 和本机绑定凭据，不上传手账。</p>
          <p>认领后，机器人会在最后绑定的群里 @ 你，群友都能看到提醒。</p>
          <p v-if="qq.binding" class="danger">重新绑定会停用增强辅助。</p>
          <div class="actions">
            <button autofocus class="soft" @click="qq.cancel">取消</button>
            <button class="primary" :disabled="qq.pending" @click="qq.issue">{{ qq.pending ? '申请中…' : '获取绑定指令' }}</button>
          </div>
        </template>
        <template v-else>
          <p>在希望接收提醒的 QQ 群发送下方指令。临时码 {{ new Date(qq.expires).toLocaleTimeString('zh-CN', {hour12:false}) }} 到期，只能认领一次。</p>
          <div class="binding"><code>{{ qq.command }}</code><button class="soft" @click="qq.copy">复制指令</button></div>
          <p class="danger">只用自己申请的码，勿转发。</p>
          <p role="status">{{ qq.hint || '等待群内认领，验证通过后自动解锁。' }}</p>
          <div class="actions"><button class="soft" @click="qq.cancel">取消绑定</button></div>
        </template>
      </template>
    </dialog>
    <dialog ref="botDialog" aria-labelledby="bot-title" @cancel.prevent="qq.cancelComparison">
      <template v-if="qq.comparison">
        <strong id="bot-title">确认同步到 Bot</strong>
        <p>将用本机名片和手账覆盖 Bot 对应记录。额外解锁项只追加，群友可查询同步后的资料。</p>
        <p>新增 {{ qq.comparison.added }} · 提升 {{ qq.comparison.raised }} · 降级 {{ qq.comparison.lowered }} · 清除 {{ qq.comparison.cleared }}</p>
        <p v-if="qq.comparison.lowered || qq.comparison.cleared" class="danger">降级与清除会覆盖 Bot 原有进度。</p>
        <div class="changes" tabindex="0">
          <CollectionChanges :data="qq.comparison.extras" bot />
          <p v-for="x in qq.comparison.identity" :key="x.name" :class="{danger:!x.to}">{{ x.name }}　{{ x.from || '未填写' }} → {{ x.to || '清空' }}</p>
          <p v-for="x in qq.comparison.changes" :key="x.key" :class="{danger:x.loss}">{{ x.name }}　{{ x.from }} → {{ x.to }}</p>
        </div>
        <div class="actions"><button autofocus class="soft" :disabled="qq.sending" @click="qq.cancelComparison">取消</button>
          <button class="primary" :disabled="qq.sending" @click="qq.sync">{{ qq.sending ? '同步中…' : '确认覆盖 Bot' }}</button></div>
      </template>
    </dialog>
    <dialog ref="prompt" aria-labelledby="enhanced-title" @cancel.prevent="cancelPrompt">
      <strong id="enhanced-title">重要提醒</strong>
      <p class="danger">开启后会读取游戏进程内存，可能导致封号，请慎用。</p>
      <p>Bot 会按房主 UID 从群资料补全缺失的星空码。上传到星布谷星笺后，房主昵称、UID、可用的星空码和行情会公开。知道 UID 的人可能读取对应的云端手账。</p>
      <p>核实玩家和刷新培育数据时会读取本人背包、问田等级、本岛露卡树等级和在田作物。等级、手动设置和培养目标按账号保存在本机。背包和在田作物不保存，培育数据不上传。</p>
      <p>本机记住总开关。开启后手账自动跟随游戏账号，关闭后使用设置里的 UID。不同账号共用有效绑定与授权，手账分开保存。</p>
      <p>选择经 Bot 自动上传的内容。本机按游戏账号保留最近最多 100 次上传明细，包含房主昵称、UID 和可核实的星空码。</p>
      <p v-if="qq.binding?.fertilizer && qq.listening">肥料发酵到期时会通知绑定的 QQ 群，群友可见。</p>
      <p v-if="access.allowed">焕彩和金色群提醒会公开房主 UID、可用的星空码、生物名称和大致方位。新图鉴和升星仅在本机显示。{{ track.settings.skipSelf ? '自己的星球仅在本机提醒。' : '' }}{{ track.monitoring ? '本次将恢复追踪。' : '' }}</p>
      <p v-if="track.settings.help">图鉴帮助会将生物名称、方位和房主信息发给 Bot。匹配本群登记后，群内会显示房主昵称、UID 和可用的星空码，并 @ 需要的人。{{ track.settings.skipSelf ? '自己的星球不发送图鉴帮助。' : '' }}</p>
      <div class="choices">
        <label v-for="(label,key) in channels" :key="key"><input type="checkbox" v-model="choices[key]" />{{ label }}</label>
      </div>
      <div class="actions"><button autofocus class="soft" @click="cancelPrompt">取消</button><button class="primary" @click="setEnabled('enable')">知晓风险并开启</button></div>
    </dialog>
    <dialog ref="dialog" aria-labelledby="game-preview" @cancel.prevent="cancel">
      <template v-if="preview">
        <strong id="game-preview">{{ preview.visiting ? '确认同步本人手账到本机' : '确认同步到本机' }}</strong>
        <p>{{ preview.profile.nick }} · UID {{ preview.profile.uid }}<template v-if="!preview.visiting"> · {{ preview.profile.starCode }}</template></p>
        <p v-if="preview.visiting">{{ preview.profile.starCode ? '星空码沿用本机记录 ' + preview.profile.starCode : '星空码未填写，本次保持为空' }}</p>
        <p v-if="preview.profile.uid !== qq.binding?.uid">只更新此 UID 的本机记录，保留原 Bot 绑定。</p>
        <p>已核实 {{ preview.counts.verified + preview.extras.verified }} 项</p>
        <p>新增 {{ preview.added }} · 提升 {{ preview.raised }} · 降级 {{ preview.lowered }} · 清除 {{ preview.cleared }}</p>
        <div class="changes" tabindex="0">
          <CollectionChanges :data="preview.extras" />
          <p v-for="x in preview.identity" :key="x.name">{{ x.name }}　{{ x.from }} → {{ x.to }}</p>
          <p v-for="x in preview.changes" :key="x.key" :class="{danger:x.loss}">{{ x.name }}　{{ x.from }} → {{ x.to }}</p>
          <p v-if="!preview.total">{{ preview.counts.verified || preview.extras.verified || preview.extras.score !== undefined ? '已核实的记录均一致' : '没有可核实的记录' }}</p>
          <details v-if="preview.skipped.length"><summary>未确认 {{ preview.skipped.length }} 项，保留原记录</summary>
            <p v-for="group in preview.skippedGroups" :key="group.reason">{{ group.reason }}（{{ group.names.length }}）<br>{{ group.names.join('、') }}</p>
          </details>
          <details v-if="preview.absentGroups.length">
            <summary>无记录 {{ preview.counts.outside + preview.counts.missing }} 项，不作变更</summary>
            <p>本地没有标记，游戏也没有返回对应进度。</p>
            <details v-for="group in preview.absentGroups" :key="group.reason">
              <summary>{{ group.reason }}（{{ group.names.length }}）</summary>
              <p>{{ group.names.join('、') }}</p>
            </details>
          </details>
        </div>
        <div class="actions"><button autofocus class="soft" :disabled="saving" @click="cancel">取消</button>
          <button class="primary" :disabled="saving || !preview.total" @click="save">{{ saving ? '保存中…' : '按读取结果覆盖' }}</button></div>
      </template>
    </dialog>
  </section>
</template>
<style scoped>
.choices { display:flex; flex-wrap:wrap; gap:4px 12px; margin:6px 0 10px }
.choices label { display:flex; align-items:center; gap:4px; min-height:28px; cursor:pointer }
.choices input { accent-color:var(--blue-book); margin:0 }
details { margin:6px 0 }
details details { margin-left:8px }
.panel, dialog { color: var(--ink); font-size: 13px; background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 16px; padding: 10px 14px }
.panel { display: grid; gap: 6px }
.sync-buttons { display:grid; grid-template-columns:1fr 1fr; gap:6px }
.sync-buttons .primary { grid-column:1 / -1 }
.sync-buttons .soft { min-height:34px }
.interval { display:flex; align-items:center; justify-content:space-between }
.interval input { width:70px; padding:3px 6px; border-radius:7px; border:1px solid var(--line-strong); background:var(--paper-card); color:var(--ink); font:inherit }
.binding { display:flex; align-items:center; gap:10px; flex-wrap:wrap }
.binding button { flex:1 }
.binding span { color:var(--ink-2); font-variant-numeric:tabular-nums }
.binding code { background:var(--blue-soft); color:var(--blue-ink); border-radius:8px; padding:5px 10px; font:700 18px Consolas,monospace; user-select:all }
.qq-status { white-space:pre-line; color:var(--ink-2); margin:0 }
.toggle, .actions { display:flex; align-items:center; justify-content:space-between; gap:8px }
.toggle { padding: 0; min-height: 28px }
.toggle kbd { margin-right:auto; font-size:12px }
.toggle span { background:var(--line-strong); border-radius:16px; width:36px; padding:3px }
.toggle span::after { content:''; display:block; border-radius:50%; background:white; width:14px; height:14px }
[aria-checked=true] span { background:var(--blue-book) }
[aria-checked=true] span::after { transform:translateX(16px) }
.primary { background:var(--yellow); color:#493c2e; min-height:34px }
p { margin:6px 0; overflow-wrap:anywhere; line-height:1.55 }
dialog { width:min(380px, 91%); max-height:90%; overflow:auto }
dialog::backdrop { background:#17203370 }
strong { font-size:16px }
.danger { color:var(--coral-ink); font-weight:700 }
.actions { margin-top:12px }
.actions button { flex:1 0 auto; min-height:34px }
.changes { max-height:42vh; overflow:auto; border-block:1px solid var(--line-strong); padding:5px 0 }
summary { cursor:pointer; color:var(--ink-2) }
</style>
