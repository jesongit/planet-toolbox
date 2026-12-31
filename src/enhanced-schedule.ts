import { onScopeDispose, watch } from 'vue'

// 手动操作先占住下一轮读取，只等当前检查结束。换号后即使马上切回来也不接续旧请求。
export function useCheckWait(busy: () => boolean) {
  let cancel: (() => void) | undefined
  onScopeDispose(() => cancel?.())
  return (current: () => boolean) => {
    if (!busy()) return
    return new Promise<'ready' | 'cancelled' | 'timeout'>(resolve => {
      function finish(result: 'ready' | 'cancelled' | 'timeout') {
        clearTimeout(timer)
        stop()
        cancel = undefined
        resolve(result)
      }
      const timer = setTimeout(() => finish('timeout'), 10_000)
      const stop = watch([current, busy], ([valid, checking]) => {
        if (!valid) finish('cancelled')
        else if (!checking) finish('ready')
      }, { flush:'sync' })
      cancel = () => finish('cancelled')
    })
  }
}

// Automatic checks use the last verified world until its deadline or an address changes.
// A generation also invalidates an in-flight probe when settings change or the user refreshes.
export function marketSchedule(
  sameWorld: (identityOnly: boolean) => Promise<boolean>,
  read: (reason: 'start' | 'switch' | 'timer' | 'retry') => Promise<boolean>,
  busy: () => boolean,
  stable: () => void,
  interval: () => number = () => 5000,
  scan: () => Promise<void> = async () => {},
  alignScan: (delay: number) => number = delay => delay,
  retryDelay: (delay: number) => number = delay => delay,
  identityOnly: () => boolean = () => false,
  gardenVisible: () => boolean = () => false,
) {
  const refresh = 5 * 60_000
  const retry = [5000, 15000, 30000, 60000, 90000]
  let generation = 0, failures = 0, deadline = 0, lastStart = 0
  let timer: number | undefined
  let reported = false
  function stop() {
    generation++
    clearTimeout(timer)
    timer = undefined
    failures = deadline = 0
    reported = false
  }
  function next(id: number, delay: number) {
    if (id === generation) timer = window.setTimeout(() => tick(id), delay)
  }
  function scanDelay(start: number) {
    const now = Date.now()
    return Math.max(0, Math.min(deadline - now, alignScan(start + interval() - now)))
  }
  function finish(id: number, success: boolean, start: number) {
    if (id !== generation) return
    reported = false
    if (success) {
      deadline = Date.now() + refresh
      failures = 0
      next(id, scanDelay(start))
    } else {
      deadline = 0
      next(id, retryDelay(retry[Math.min(failures++, retry.length - 1)]))
    }
  }
  async function tick(id: number) {
    if (id !== generation) return
    timer = undefined
    if (busy()) return next(id, retryDelay(interval()))
    const start = Date.now()
    lastStart = start
    let reason: Parameters<typeof read>[0] = failures ? 'retry' : deadline ? 'timer' : 'start'
    const idle = identityOnly()
    // 培育页可见时沿用完整检查的五分钟周期。其余时间只检查身份。
    if ((idle && !gardenVisible()) || (deadline && Date.now() < deadline)) {
      const same = await sameWorld(idle).catch(() => false)
      if (id !== generation) return
      if (same) {
        if (!reported) stable()
        reported = true
        // 只核实玩家时不触发定时行情复查或扫描，只有身份失效才需要重新读取。
        if (idle) return next(id, interval())
        if (!busy()) await scan()
        return next(id, scanDelay(start))
      }
      if (busy()) return next(id, retryDelay(interval()))
      reason = 'switch'
    }
    finish(id, await read(reason), start)
  }
  function start(delay: number) {
    stop()
    next(generation, delay)
  }
  // 仅调整下一帧。已在途的一轮会自行读取新间隔，不重置行情复查期限或失败退避。
  function retime(immediate = false) {
    if (timer === undefined || (!deadline && !(immediate && failures))) return
    clearTimeout(timer)
    next(generation, immediate ? 0 : scanDelay(lastStart))
  }
  async function manual(refreshNow: () => Promise<boolean>) {
    stop()
    const id = generation
    const start = Date.now()
    lastStart = start
    finish(id, await refreshNow(), start)
  }
  return { start, stop, manual, retime }
}
