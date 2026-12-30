import { publishListing, type Profile } from './shop-publish.ts'
import type { ShopListingScan } from './shop-listing.ts'

type Session = { id: number; submitted: Set<string>; commonTabs: Set<string>; lastScan?: string }
type SavedScan = Pick<ReturnType<typeof import('./capture.ts').mergeScan>, 'entries' | 'removed'>
type CaptureTask = { token: number; session: Session; outcome: string; saved?: SavedScan }

// The initial single press and its continuous follow-ups share one publication history.
// Reserve before sending, since a lost reply cannot establish that nothing went live.
export function publishOnce(task: CaptureTask, scan: ShopListingScan, profile: Profile | undefined,
  submit: Parameters<typeof publishListing>[2]) {
  const key = (id: number) => JSON.stringify([profile?.uid, scan.tab, id])
  task.outcome = 'shop_skipped'
  return publishListing(scan, profile, async (data, ids, names) => {
    for (const id of ids) task.session.submitted.add(key(id))
    task.outcome = 'publish_failed'
    await submit(data, ids, names)
    task.outcome = 'published'
  }, items => {
    // 先排除常驻商品，再按本轮实际发送的编号去重。纯常驻页每个页签只提示一次。
    if (!items.length && !task.session.commonTabs.has(scan.tab)) {
      task.session.commonTabs.add(scan.tab)
      task.outcome = 'shop_common'
      return items
    }
    const fresh = items.filter(item => !task.session.submitted.has(key(item.itemId)))
    if (fresh.length) return fresh
    task.outcome = 'duplicate'
  })
}

type CaptureIO = {
  available: () => boolean
  run: (token: number, current: () => boolean, task: CaptureTask) => Promise<string>
  finish: (token: number, message: string, outcome: string, saved?: SavedScan) => Promise<void>
  report: (message: string) => void
  fallback: (message: string) => void
}

// 每个原生请求只能结束一次。取消时不等取帧、模板或存盘，迟到结果不能释放下一次请求。
export function createManualCapture(io: CaptureIO) {
  let active: CaptureTask | undefined
  let session: Session | undefined
  async function finish(token: number, message = '', outcome = 'cancelled', saved?: SavedScan) {
    try { await io.finish(token, message, outcome, saved) }
    catch { if (message && !active && io.available()) io.fallback(message) }
  }
  function cancel(expected?: number) {
    if (!active || (expected !== undefined && expected !== active.token)) return
    const { token } = active
    active = undefined
    void finish(token)
  }
  async function receive(token: number, runId = token) {
    if (!Number.isInteger(token) || token <= 0 || token > 0xffffffff || active?.token === token) return
    if (!io.available()) return finish(token)
    cancel()
    if (session?.id !== runId) session = { id: runId, submitted: new Set(), commonTabs: new Set() }
    const task: CaptureTask = active = { token, session, outcome: 'frame_failed' }
    const current = () => active === task && io.available()
    let message = ''
    try {
      message = await io.run(token, current, task)
    } catch (error) {
      const reason = typeof error === 'string' ? error : error instanceof Error ? error.message : ''
      message = '图鉴未导入\n' + (reason.replace(/\s+/g, ' ').trim() || '请重试')
    } finally {
      if (active === task) {
        active = undefined
        if (!io.available()) message = ''
        if (message) io.report(message)
        if (io.available()) await finish(token, message, task.outcome, task.saved)
        else await finish(token)
      }
    }
  }
  return { receive, cancel, busy: () => !!active }
}
