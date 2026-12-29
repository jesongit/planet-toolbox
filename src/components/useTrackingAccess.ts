import { onScopeDispose, ref, watch } from 'vue'
import { journalTrace } from '../journal-actions.ts'
import type { enhancedNotices } from '../enhanced-notice.ts'

// 原生端以 Bot 的时间计算北京时间次日检查点及授权剩余时间。权限不落盘。
export type TrackingAccess = { allowed: boolean; refreshInMs: number; expiresInMs: number | null; fallback?: boolean }
type Options = {
  account(): string
  offline(): boolean
  request(uid: string): Promise<TrackingAccess>
  invalid(error: unknown): boolean
  show: ReturnType<typeof enhancedNotices>['show']
  revoked(): void
  granted(): void
}
const minute = 60_000
const day = 24 * 60 * minute
const positive = (n: number) => Number.isSafeInteger(n) && n > 0
function valid(data: TrackingAccess) {
  return typeof data?.allowed === 'boolean' && positive(data.refreshInMs) && data.refreshInMs <= day &&
    (data.expiresInMs === null || (data.allowed && positive(data.expiresInMs)))
}

export function useTrackingAccess(options: Options) {
  const allowed = ref(false)
  let generation = 0, pending = false, previous = false, retry = false, disposed = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let start = 0, monotonic = 0, next = Infinity, expiry = Infinity
  let lastDenied = -Infinity
  const elapsed = () => Math.max(Date.now() - start, performance.now() - monotonic)
  function schedule(delay: number, lifetime: number | null, failed = false) {
    start = Date.now()
    monotonic = performance.now()
    next = delay
    expiry = lifetime ?? Infinity
    retry = failed
    arm()
  }
  function arm() {
    clearTimeout(timer)
    // 只在本机核对时间，避免系统挂起后 WebView 延迟触发长定时器。
    timer = setTimeout(resume, Math.max(1, Math.min(minute, Math.min(next, expiry) - elapsed())))
  }
  function stop(reason: 'expired' | 'denied', log = journalTrace()) {
    expiry = Infinity
    allowed.value = false
    log(`enhanced_grant_${reason}`)
    if (!previous) return
    previous = false
    options.revoked()
    options.show(log, 'tracking', reason === 'expired' ? '授权已到期，追踪已停用' : '授权已撤销，追踪已停用')
  }
  async function refresh(reason: 'start' | 'daily' | 'retry' | 'enable' | 'recheck', loss: 'expired' | 'denied' = 'denied') {
    const uid = options.account()
    // 手动开启时权限可能刚变更。用新的查询取代更早发出的请求，迟到的结果由 generation 丢弃。
    if (!uid || disposed || (pending && reason !== 'enable')) return
    clearTimeout(timer)
    const id = ++generation
    const recovering = retry
    const log = journalTrace()
    log(`enhanced_grant_${reason}`)
    pending = true
    allowed.value = false
    const current = () => !disposed && id === generation && uid === options.account()
    try {
      const data = await options.request(uid)
      if (!current()) return log('enhanced_cancelled')
      if (!valid(data)) throw 'invalid'
      schedule(data.refreshInMs, data.expiresInMs)
      if (!data.allowed) return stop(loss, log)
      if (data.fallback === true) log('enhanced_grant_fallback')
      if (!previous) options.granted()
      if (!previous && reason === 'enable') options.show(log, 'tracking', '已获得生物追踪授权')
      if (previous && recovering) options.show(log, 'tracking', '授权验证已恢复')
      previous = allowed.value = true
      log('enhanced_grant_allowed')
    } catch (e) {
      if (!current()) return log('enhanced_cancelled')
      if (options.invalid(e)) return log('enhanced_grant_unbound')
      if (previous && !retry) options.show(log, 'tracking', '授权验证未完成，已暂停追踪')
      const code = e === 'timeout' || e === 'request_timeout' ? 'timeout' : e === 'network' ? 'network'
        : e === 'tracking_refresh' ? 'boundary' : 'failed'
      log(`enhanced_grant_${code}`)
      // 失败期间保持隐藏，联网事件可提前唤起一次重试。
      schedule(code === 'boundary' ? 1000 : minute, null, true)
    } finally {
      if (id === generation) pending = false
    }
  }
  function resume() {
    if (disposed || !options.account() || pending) return
    const age = elapsed()
    if (age >= next) return void refresh(retry ? 'retry' : 'daily')
    if (age >= expiry) return void refresh('recheck', 'expired')
    arm()
  }
  function online() {
    if (retry) void refresh('retry')
    else resume()
  }
  function current() {
    if (allowed.value && elapsed() >= Math.min(next, expiry)) resume()
    return allowed.value && !disposed
  }
  function rejected(error: unknown) {
    if (error !== 'tracking_denied' && error !== 'tracking_refresh') return false
    if (allowed.value) {
      if (error === 'tracking_refresh') void refresh('daily')
      else if (performance.now() - lastDenied < minute) {
        // 查询成功后立即再次被拒，不让重查与自动恢复循环触发。
        allowed.value = false
        journalTrace()('enhanced_grant_denied')
        schedule(minute, null, true)
      } else {
        lastDenied = performance.now()
        void refresh('recheck')
      }
    }
    return true
  }
  watch(options.account, account => {
    clearTimeout(timer)
    generation++
    lastDenied = -Infinity
    next = expiry = Infinity
    previous = pending = retry = allowed.value = false
    if (account) void refresh('start')
  }, { immediate: true, flush: 'sync' })
  watch(options.offline, offline => { if (!offline) online() })
  window.addEventListener('online', online)
  window.addEventListener('focus', resume)
  window.addEventListener('pageshow', resume)
  document.addEventListener('visibilitychange', resume)
  onScopeDispose(() => {
    disposed = true
    clearTimeout(timer)
    window.removeEventListener('online', online)
    window.removeEventListener('focus', resume)
    window.removeEventListener('pageshow', resume)
    document.removeEventListener('visibilitychange', resume)
  })
  return { allowed, current, rejected, checkOnEnable: () => refresh('enable') }
}
