import { computed, ref, watch } from 'vue'
import type { Item } from '../catalog-core.ts'
import { journalTrace } from '../journal-actions.ts'
import { creatureAlerts, readTracking, trackingDefaults, trackingOwner, validInterval,
  type Sighting, type Tracking, type TrackingOwner } from '../enhanced-track.ts'
import type { enhancedNotices } from '../enhanced-notice.ts'
import type { useQqGroup } from '../qq-group.ts'

type Group = ReturnType<typeof useQqGroup>
type Trace = ReturnType<typeof journalTrace>
const ownerMissing = '未确认房主，已跳过追踪'
type Options = {
  account(): string
  session(): number
  authorized(): boolean
  currentAccess(): boolean
  rejected(error: unknown): boolean
  schedule(): void
  read(session: number): Promise<Sighting[]>
  notify: Group['notify']
  notifyError: Group['notifyError']
  failure(error: unknown, trace: Trace): string
  show: ReturnType<typeof enhancedNotices>['show']
  items: Item[]
}

export function useTracking(options: Options) {
  const settings = ref<Tracking>({ ...trackingDefaults })
  const alerts = creatureAlerts(options.items)
  const active = computed(() => options.authorized() && settings.value.enabled &&
    (settings.value.rainbow || settings.value.gold || settings.value.journal))
  const status = ref('')
  const scanning = ref(false)
  let generation = 0, mutedUntil = 0, lastError = ''
  let world: TrackingOwner | undefined
  const storageKey = () => 'xingjian.toolbox.enhanced.tracking.v1.' + options.account()
  function reset() {
    generation++
    mutedUntil = 0
    world = undefined
    lastError = status.value = ''
  }
  watch(options.account, account => {
    reset()
    // 开关、授权复查和场景重查只停止当前任务。同一账号保留按房主隔离的个体记录。
    alerts.reset()
    settings.value = { ...trackingDefaults }
    if (!account) return
    try { settings.value = readTracking(localStorage.getItem(storageKey())) }
    catch { status.value = '读取偏好失败，生物追踪已关闭' }
  }, { immediate: true, flush: 'sync' })
  watch(options.authorized, allowed => {
    if (!allowed) generation++
  }, { flush: 'sync' })
  function turnOff(save: boolean) {
    reset()
    if (!settings.value.enabled) return
    settings.value = { ...settings.value, enabled:false }
    if (save && options.account()) {
      try { localStorage.setItem(storageKey(), JSON.stringify(settings.value)) }
      catch { journalTrace()('enhanced_storage') }
    }
  }
  function set(change: Partial<Tracking>) {
    const log = journalTrace()
    if (!options.session() || !options.currentAccess()) return
    const next = { ...settings.value, ...change }
    if (!validInterval(next.interval)) {
      log('enhanced_invalid')
      status.value = '扫描间隔需为 1 至 3600 的整数秒'
      return options.show(log, 'tracking', status.value)
    }
    const before = active.value
    let saved = true
    try { localStorage.setItem(storageKey(), JSON.stringify(next)) }
    catch {
      log('enhanced_storage')
      saved = false
      if (!Object.values(change).includes(false)) {
        status.value = '生物追踪设置未保存'
        return options.show(log, 'tracking', status.value)
      }
    }
    settings.value = next
    generation++
    if ('enabled' in change) log(next.enabled ? 'enhanced_track_on' : 'enhanced_track_off')
    else if ('gold' in change) log(next.gold ? 'enhanced_track_gold_on' : 'enhanced_track_gold_off')
    else log('enhanced_track_preferences')
    const label = 'enabled' in change ? '生物追踪' : 'rainbow' in change ? '焕彩提醒' : 'gold' in change ? '金色提醒' : '图鉴提醒'
    const summary = 'interval' in change ? '扫描间隔 ' + next.interval + ' 秒' :
      label + (Object.values(change)[0] ? '已开启' : '已关闭')
    status.value = !saved ? '设置未保存，重启后请核对' : next.enabled && !active.value ? '已暂停扫描，所有提醒都已关闭' : ''
    if (!active.value) world = undefined
    options.show(log, 'tracking', [summary, status.value].filter(Boolean).join('\n'))
    if (before !== active.value || 'interval' in change) options.schedule()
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
    options.show(log, 'tracking', message)
  }
  async function scan(profile?: TrackingOwner, switched = false) {
    const session = options.session()
    if (!session || !active.value || !options.currentAccess()) return
    const owner = profile === undefined && !switched ? world : trackingOwner(profile)
    const changed = !!world && !!owner && owner.uid !== world.uid
    if (switched || owner?.uid !== world?.uid || owner?.nick !== world?.nick || owner?.starCode !== world?.starCode) generation++
    world = owner
    if (scanning.value) return
    const id = generation
    const current = () => session === options.session() && id === generation && active.value && options.currentAccess()
    const log = journalTrace()
    log('enhanced_track_scan')
    if (changed) log('enhanced_track_map_changed')
    if (!owner) {
      log('enhanced_track_owner_missing')
      return fail(log, ownerMissing)
    }
    if (lastError === ownerMissing) {
      lastError = ''
      if (status.value === ownerMissing) status.value = ''
    }
    scanning.value = true
    try {
      const rows = await options.read(session)
      if (!current()) return log('enhanced_cancelled')
      if (Date.now() < mutedUntil) return log('enhanced_track_suppressed')
      let duplicate = false
      const result = alerts.collect(rows, settings.value, owner, () => { duplicate = true })
      if (!result) return log(duplicate ? 'enhanced_track_individual_seen' : 'enhanced_track_unchanged')
      log(owner.nick ? 'enhanced_track_owner_named' : 'enhanced_track_owner_uid')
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
      if (!current() || options.rejected(e)) return log('enhanced_cancelled')
      fail(log, '扫描未完成 · ' + options.failure(e, log))
    } finally { scanning.value = false }
  }
  return { settings, active, status, scanning, scan, set, editInterval, reset, turnOff }
}
