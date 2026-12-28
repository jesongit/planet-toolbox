// Automatic checks use the last verified world until its deadline or an address changes.
// A generation also invalidates an in-flight probe when settings change or the user refreshes.
export function marketSchedule(
  sameWorld: () => Promise<boolean>,
  read: (reason: 'start' | 'switch' | 'timer' | 'retry') => Promise<boolean>,
  busy: () => boolean,
  stable: () => void,
  interval: () => number = () => 5000,
  scan: () => Promise<void> = async () => {},
) {
  const refresh = 5 * 60_000
  const retry = [5000, 15000, 30000, 60000, 90000]
  let generation = 0, failures = 0, deadline = 0
  let timer: number | undefined
  let reported = false
  function stop() {
    generation++
    clearTimeout(timer)
    failures = deadline = 0
    reported = false
  }
  function next(id: number, delay: number) {
    if (id === generation) timer = window.setTimeout(() => tick(id), delay)
  }
  function finish(id: number, success: boolean, start: number) {
    if (id !== generation) return
    reported = false
    if (success) {
      deadline = Date.now() + refresh
      failures = 0
      next(id, Math.min(refresh, Math.max(0, start + interval() - Date.now())))
    } else {
      deadline = 0
      next(id, retry[Math.min(failures++, retry.length - 1)])
    }
  }
  async function tick(id: number) {
    if (id !== generation) return
    if (busy()) return next(id, interval())
    const start = Date.now()
    let reason: Parameters<typeof read>[0] = failures ? 'retry' : deadline ? 'timer' : 'start'
    if (deadline && Date.now() < deadline) {
      const same = await sameWorld().catch(() => false)
      if (id !== generation) return
      if (same) {
        if (!reported) stable()
        reported = true
        if (!busy()) await scan()
        return next(id, Math.max(0, Math.min(start + interval(), deadline) - Date.now()))
      }
      if (busy()) return next(id, interval())
      reason = 'switch'
    }
    finish(id, await read(reason), start)
  }
  function start(delay: number) {
    stop()
    next(generation, delay)
  }
  async function manual(refreshNow: () => Promise<boolean>) {
    stop()
    const id = generation
    const start = Date.now()
    finish(id, await refreshNow(), start)
  }
  return { start, stop, manual }
}
