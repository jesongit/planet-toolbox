import { computed, onScopeDispose, ref, watch } from 'vue'
import type { Item } from '../catalog-core.ts'
import { journalTrace } from '../journal-actions.ts'
import { creatureAlerts, readTracking, saveTracking, targetBanner, trackingDefaults, trackingOwner, validInterval,
  type HelpOffer, type HelpReceipt, type ScanFrame, type Tracking, type TrackingOwner } from '../enhanced-track.ts'
import type { enhancedNotices } from '../enhanced-notice.ts'
import type { useQqGroup } from '../qq-group.ts'

type Group = ReturnType<typeof useQqGroup>
type Trace = ReturnType<typeof journalTrace>
const ownerMissing = '未确认房主，已跳过本轮扫描'
const transient = (error: unknown) =>
  error === 'changed' || error === 'incomplete' || error === 'busy' || error === 'timeout'
type Options = {
  account(): string
  player?(): string
  session(): number
  authorized(): boolean
  currentAccess(): boolean
  rejected(error: unknown): boolean
  schedule(refreshWorld: boolean): void
  panel?: {
    open: boolean
    settings: { interval: number }
    hold(log: Trace, reason: string): boolean
    wait(log: Trace): Promise<void>
    ready(log: Trace): void
  }
  read(session: number, panel: boolean, helpOnly: boolean, collectHelp: boolean): Promise<ScanFrame>
  banner(session: number, message: string): Promise<'accepted' | 'failed'>
  notify: Group['notify']
  offer(args: HelpOffer): Promise<HelpReceipt | null>
  notifyError: Group['notifyError']
  failure(error: unknown, trace: Trace): string
  show: ReturnType<typeof enhancedNotices>['show']
  items: Item[]
}

export function useTracking(options: Options) {
  const settings = ref<Tracking>({ ...trackingDefaults })
  const alerts = creatureAlerts(options.items)
  const monitoring = computed(() => options.authorized() && settings.value.enabled)
  const assisting = computed(() => !!options.account() && settings.value.help)
  const usesTracking = computed(() => monitoring.value || !!(options.authorized() && options.panel?.open))
  const active = computed(() => usesTracking.value || assisting.value)
  const interval = computed(() => monitoring.value ? settings.value.interval : trackingDefaults.interval)
  const feature = () => monitoring.value ? 'tracking' : assisting.value ? 'help' : 'panel'
  const period = computed(() => active.value ? Math.min(
    monitoring.value || assisting.value ? interval.value : Infinity,
    usesTracking.value && options.panel?.open ? options.panel.settings.interval : Infinity,
  ) * 1000 : 5000)
  const status = ref('')
  const helpStatus = ref('')
  const scanning = ref(false)
  let generation = 0, mutedUntil = 0, lastError = '', worldError = '', notifyAt = 0
  let panelId = 0, retryFrame = false, deferred = false
  let helping = false, helpAfter = 0
  let world: TrackingOwner | undefined
  let bannerText: string | undefined = '', bannerRevision = 0
  let bannerQueue = Promise.resolve()
  let expiry: ReturnType<typeof setTimeout> | undefined
  // 有变化才更新，按顺序交给原生浮窗。旧帧不能在切图或停用后再显示。
  function display(text: string, log = journalTrace()) {
    clearTimeout(expiry)
    expiry = undefined
    if (text === bannerText) return
    bannerText = text
    const version = ++bannerRevision, session = options.session()
    bannerQueue = bannerQueue.then(async () => {
      if (text && (version !== bannerRevision || !session || session !== options.session() || !options.currentAccess())) return
      const result = await options.banner(session, text).catch(() => 'failed')
      if (result === 'accepted') {
        log(text ? 'enhanced_track_banner_set' : 'enhanced_track_banner_clear')
      } else {
        if (version === bannerRevision) bannerText = undefined
        log('enhanced_track_banner_failed')
      }
    })
  }
  function holdBanner(log: Trace) {
    if (bannerText && expiry === undefined) expiry = setTimeout(() => display('', log), 3000)
  }
  onScopeDispose(() => display(''))
  const storageKey = () => 'xingjian.toolbox.enhanced.tracking.v1.' + options.account()
  function reset() {
    display('')
    generation++
    mutedUntil = 0
    notifyAt = 0
    retryFrame = deferred = false
    world = undefined
    worldError = lastError = status.value = helpStatus.value = ''
  }
  watch(options.account, account => {
    reset()
    helpAfter = 0
    // 开关、授权复查和场景重查只停止当前任务。同一账号保留按房主隔离的个体记录。
    alerts.reset()
    settings.value = { ...trackingDefaults }
    if (!account) return
    try { settings.value = readTracking(localStorage.getItem(storageKey())) }
    catch { status.value = '读取偏好失败，已保持关闭' }
  }, { immediate: true, flush: 'sync' })
  watch([options.authorized, options.session], ([allowed, session]) => {
    if (!session || (!allowed && (settings.value.enabled || options.panel?.open))) {
      generation++
      display('')
      status.value = ''
    }
  }, { flush: 'sync' })
  watch(() => options.panel?.open, () => {
    panelId++
    retryFrame = false
  }, { flush: 'sync' })
  function turnOff(save: boolean) {
    if (!settings.value.enabled) return
    reset()
    settings.value = { ...settings.value, enabled:false }
    if (save && options.account()) {
      try { localStorage.setItem(storageKey(), saveTracking(settings.value)) }
      catch { journalTrace()('enhanced_storage') }
    }
  }
  function set(change: Partial<Tracking>) {
    const log = journalTrace()
    const forHelp = 'help' in change || ('skipSelf' in change && !monitoring.value && assisting.value)
    const publicChange = Object.keys(change).every(key => key === 'help' || (key === 'skipSelf' && assisting.value))
    if (!options.session() || !options.account() || (!publicChange && !options.currentAccess())) {
      if (forHelp) log('enhanced_help_disabled')
      return
    }
    const next = { ...settings.value, ...change }
    if (!validInterval(next.interval)) {
      log('enhanced_invalid')
      status.value = '扫描间隔需为 1 至 3600 的整数秒'
      return options.show(log, 'tracking', status.value)
    }
    const before = monitoring.value
    let saved = true
    try { localStorage.setItem(storageKey(), saveTracking(next)) }
    catch {
      log(forHelp ? 'enhanced_help_storage' : 'enhanced_storage')
      saved = false
      if (!Object.values(change).includes(false)) {
        if (forHelp) {
          helpStatus.value = '图鉴帮助设置未保存'
          return options.show(log, 'help', helpStatus.value)
        }
        status.value = '生物追踪设置未保存'
        return options.show(log, 'tracking', status.value)
      }
    }
    settings.value = next
    generation++
    notifyAt = 0
    deferred = false
    if ('enabled' in change) log(next.enabled ? 'enhanced_track_on' : 'enhanced_track_off')
    else if ('gold' in change) log(next.gold ? 'enhanced_track_gold_on' : 'enhanced_track_gold_off')
    else if ('help' in change) log(next.help ? 'enhanced_help_on' : 'enhanced_help_off')
    else if ('skipSelf' in change) log(`enhanced_${forHelp ? 'help' : 'track'}_skip_self_${next.skipSelf ? 'on' : 'off'}`)
    else log('enhanced_track_preferences')
    const label = 'enabled' in change ? '生物追踪' : 'skipSelf' in change ? '不播报自己'
      : 'help' in change ? '图鉴帮助' : 'rainbow' in change ? '焕彩提醒（群）' : '金色提醒（群）'
    const summary = 'interval' in change ? '扫描间隔 ' + next.interval + ' 秒' :
      label + (Object.values(change)[0] ? '已开启' : '已关闭')
    status.value = monitoring.value && !next.rainbow && !next.gold && !next.help ? '仅在本机提醒' : ''
    if (forHelp) helpStatus.value = ''
    const warning = '设置未保存，重启后请核对'
    if (!saved) {
      if (forHelp) helpStatus.value = warning
      else status.value = warning
    }
    if (!active.value) world = undefined
    if (!monitoring.value) display('', log)
    options.show(log, forHelp ? 'help' : 'tracking', [summary, change.help && '匹配登记后在群内展示房主昵称、UID 和可用的星空码', forHelp ? helpStatus.value : status.value].filter(Boolean).join('\n'))
    if (before !== monitoring.value || 'interval' in change || 'help' in change) options.schedule('help' in change)
  }
  function editInterval(event: Event) {
    const input = event.target as HTMLInputElement
    set({ interval: input.valueAsNumber })
    input.value = String(settings.value.interval)
  }
  function fail(log: Trace, message: string) {
    status.value = message
    if (message === lastError) return log('enhanced_notice_unchanged')
    lastError = message
    options.show(log, feature(), message)
  }
  function waitingForWorld(log: Trace, message: string) {
    if (status.value !== message) options.show(log, feature(), '等待扫描 · ' + message)
    worldError = status.value = message
  }
  function defer(log: Trace) {
    if ((monitoring.value || assisting.value) && !deferred && performance.now() >= notifyAt) {
      deferred = true
      log(monitoring.value ? 'enhanced_track_deferred' : 'enhanced_help_deferred')
    }
  }
  function hasWorld() { return !!world }
  async function leaveWorld(log: Trace) {
    display('', log)
    generation++
    world = undefined
    notifyAt = 0
    deferred = false
    if (options.panel?.open) await options.panel.wait(log)
  }
  async function worldFailed(log: Trace, error: unknown, message: string, verified: boolean) {
    if (verified && world && transient(error) && options.panel?.open) {
      defer(log)
      holdBanner(log)
      if (options.panel.hold(log, message)) return true
    } else await leaveWorld(log)
    if (active.value && options.session()) waitingForWorld(log, message)
    return false
  }
  function retryDelay(fallback: number) {
    // 仍在用插件窗口时及时复核，避免上次的长间隔或已过期的提醒形成长时间空白或忙循环。
    return options.panel?.open ? Math.max(200, Math.min(1000, period.value, fallback)) : fallback
  }
  function alignScan(delay: number) {
    if (retryFrame && options.panel?.open) return retryDelay(delay)
    if (deferred) return Math.max(200, delay)
    if ((!monitoring.value && !assisting.value) || !notifyAt) return delay
    const remaining = Math.ceil(notifyAt - performance.now())
    // 4 秒窗口刷新和 5 秒提醒应在第 4、5 秒各读一次。原本重合的轮次若只差一次探测的
    // 少量耗时，稍等到提醒到期，共用一帧，避免紧接着再读一遍。
    const tolerance = options.panel?.open ? Math.min(50, period.value / 10) : 0
    return remaining <= delay + tolerance ? Math.max(0, remaining) : delay
  }
  async function help(helpId:number, owner:TrackingOwner, current:()=>boolean, log:Trace) {
    helping = true
    log('enhanced_help_prepare')
    try {
      const reply = await options.offer({session:options.session(), uid:options.account(), ownerUid:owner.uid,
        ...(owner.starCode && {starCode:owner.starCode}), helpId, names:alerts.names})
      if (!current()) return log('enhanced_help_cancelled')
      if (reply === null) return log('enhanced_help_unchanged')
      log('enhanced_help_post')
      if (reply?.ok !== true || ![reply.matched, reply.notified].every(n => Number.isSafeInteger(n) && n >= 0)
          || reply.matched > 256 || (!reply.matched && reply.notified)) throw 'unknown'
      helpStatus.value = ''
      if (!reply.notified) return log(reply.matched ? 'enhanced_help_suppressed' : 'enhanced_help_unmatched')
      log('enhanced_help_sent')
      options.show(log,'help', '已提醒 ' + reply.notified + ' 位群友')
    } catch (error) {
      if (!current()) return log('enhanced_help_cancelled')
      if (error === 'changed' || error === 'disabled') return log('enhanced_help_stale')
      // 旧版 Bot 可能仍拒绝普通用户的互助。不能因此撤销单独核实的追踪权限。
      const denied = error === 'tracking_denied' || error === 'tracking_refresh'
      if (denied || error === 'rate_limited') helpAfter = Date.now() + 60000
      log(denied ? 'enhanced_help_server_denied' : 'enhanced_help_failed')
      const reason = denied ? 'Bot 尚未开放图鉴帮助，请联系管理员更新'
        : error === 'invalid_binding' || error === 'unbound' || error === 'account_changed'
          ? options.failure(error,log) : options.notifyError(log,error)
      if (!current()) return
      const message = '图鉴帮助未确认 · ' + reason
      if (helpStatus.value === message) return log('enhanced_notice_unchanged')
      helpStatus.value = message
      options.show(log,'help', message)
    } finally { helping = false }
  }
  async function scan(profile?: TrackingOwner, switched = false) {
    const session = options.session()
    if (!session || !active.value) return
    const privileged = usesTracking.value && options.currentAccess()
    if (!privileged && !assisting.value) return
    const owner = profile === undefined && !switched ? world : trackingOwner(profile)
    const changed = !!world && !!owner && owner.uid !== world.uid
    if (switched || owner?.uid !== world?.uid || owner?.starCode !== world?.starCode) generation++
    world = owner
    const id = generation
    const current = () => session === options.session() && id === generation &&
      (privileged ? usesTracking.value && options.currentAccess() : assisting.value)
    const log = journalTrace()
    if (switched || changed || !owner) display('', log)
    const panel = privileged && options.panel?.open ? options.panel : undefined
    const windowId = panelId
    if (panel && (switched || changed || !owner)) {
      await panel.wait(log)
      if (!current() || windowId !== panelId) return log('enhanced_cancelled')
    }
    if (scanning.value) return
    // 互助、追踪和窗口共用一帧。窗口刷新更频繁时，群提醒仍只在到期时执行。
    const start = performance.now()
    const monitor = privileged && monitoring.value
    const due = (monitor || assisting.value) && (deferred || !panel || switched || changed || start >= notifyAt)
    if (due && monitor) log('enhanced_track_scan')
    if (due && assisting.value) log('enhanced_help_scan')
    if (changed && privileged) log('enhanced_track_map_changed')
    if (!owner) {
      retryFrame = !!panel
      notifyAt = 0
      defer(log)
      if (privileged) log('enhanced_track_owner_missing')
      if (assisting.value) log('enhanced_help_owner_missing')
      return fail(log, ownerMissing)
    }
    if (worldError && status.value === worldError) status.value = ''
    worldError = ''
    if (lastError === ownerMissing) {
      lastError = ''
      if (status.value === ownerMissing) status.value = ''
    }
    const player = options.player?.() ?? options.account()
    const skip = settings.value.skipSelf && owner.uid === player
    const collectHelp = due && assisting.value && !skip && !helping && Date.now() >= helpAfter
    if (due && assisting.value && !collectHelp) log(skip ? 'enhanced_help_self_skipped' : 'enhanced_help_deferred')
    if (!privileged && !collectHelp) {
      deferred = false
      notifyAt = 0
      return
    }
    const cancelled = () => log(privileged ? 'enhanced_cancelled' : 'enhanced_help_cancelled')
    scanning.value = true
    try {
      const {rows, helpId} = await options.read(session, !!panel, !privileged, collectHelp)
      // 提醒偏好改变会使旧提醒失效。同期已经送达同一窗口、同一房主的有效帧仍能取消过期清理。
      if (panel && panelId === windowId && world === owner && session === options.session() && options.currentAccess()) {
        panel.ready(log)
      }
      if (!current() || (panel && windowId !== panelId)) return cancelled()
      retryFrame = false
      if (lastError.startsWith('扫描未完成')) {
        if (status.value === lastError) status.value = ''
        lastError = ''
      }
      if (!due && expiry === undefined) return
      const targets = monitor ? alerts.match(rows, settings.value) : []
      if (monitor) display(targetBanner(targets), log)
      if (!due) return
      if (deferred && monitor) log('enhanced_track_resumed')
      deferred = false
      notifyAt = start + interval.value * 1000
      if (collectHelp) {
        if (helpId && Number.isSafeInteger(helpId) && helpId > 0) void help(helpId, owner, current, log)
        else log('enhanced_help_scan_failed')
      }
      if (!monitor) return
      if (skip) return log('enhanced_track_self_skipped')
      if (!targets.length) return log('enhanced_track_unchanged')
      if (!targets.some(target => target.groupText)) return log('enhanced_track_skipped')
      if (Date.now() < mutedUntil) return log('enhanced_track_suppressed')
      const result = alerts.collect(targets, owner, player)
      if (!result) return log('enhanced_track_individual_seen')
      log('enhanced_track_owner_uid')
      if (owner.starCode) log('enhanced_track_owner_code')
      if (result.gold) log('enhanced_track_gold_hit')
      log('enhanced_track_alert')
      const summary = '发现 ' + result.count + ' 个目标'
      options.show(log, 'tracking', summary + '，正在通知 QQ 群', true)
      // Do not stall scene detection on the network. A send with no receipt is never replayed.
      void options.notify(session, result.message, log, 'tracking').then(() => {
        log('enhanced_track_sent')
        if (!current()) return
        status.value = summary + '，群提醒已发送'
        lastError = ''
        options.show(log, 'tracking', status.value)
      }).catch(error => {
        if (!current() || options.rejected(error)) return log('enhanced_cancelled')
        const reason = options.notifyError(log, error)
        if (error === 'rate_limited') mutedUntil = Date.now() + 60000
        fail(log, '群提醒未确认 · ' + reason)
      })
    } catch (e) {
      if (!current() || (panel && windowId !== panelId) || (privileged && options.rejected(e))) return cancelled()
      if (collectHelp) log('enhanced_help_scan_failed')
      const message = options.failure(e, log)
      if (!current()) return log('enhanced_cancelled')
      retryFrame = !!panel
      if (due) notifyAt = 0
      defer(log)
      if (transient(e) && !switched && !changed) {
        holdBanner(log)
        if (panel && panel.hold(log, message)) return
      } else display('', log)
      if ((panel || collectHelp) && (e === 'changed' || e === 'world' || e === 'profile' || e === 'loading' || e === 'missing' || e === 'multiple')) {
        // 必须重新读取房主，不能在下轮轻量检查后继续沿用先前身份。
        world = undefined
        notifyAt = 0
      }
      if (panel) await panel.wait(log)
      if (!current() || (panel && windowId !== panelId)) return log('enhanced_cancelled')
      fail(log, '扫描未完成 · ' + message)
    } finally { scanning.value = false }
  }
  return { settings, active, usesTracking, assisting, monitoring, period, status, helpStatus, scanning, scan, alignScan, waitingForWorld,
    hasWorld, leaveWorld, worldFailed, retryDelay, set, editInterval, reset, turnOff }
}
