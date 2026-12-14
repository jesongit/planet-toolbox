import { cropPeriod, shopPeriod } from '../offline/functions/period.ts'
import { cachedBoard, parseBoard, PeriodEnded, saveBoard, sections, type Section, type Snapshot, type Lookup } from './market-data.ts'
import type { Item } from './model.ts'

type Read = (section: Section, fresh: boolean) => Promise<unknown>
type Publish = (rows: Item[], busy: boolean, status: string) => void
const names = { crops: '菜市', consignments: '寄售', shop: '商店' }

// Each board owns its retry and expiry. A slow shop must not delay the crop reset.
export function startMarket(read: Read, lookup: Lookup, publish: Publish, minutes = 5, active = true) {
  let interval = minutes * 60_000
  const nextReset = (section: Section, now: number) => Date.parse((section === 'crops' ? cropPeriod : shopPeriod)(now).resetAt)
  const boards = sections.map(section => ({ section, snapshot: cachedBoard(section, lookup, Date.now()),
    reset: nextReset(section, Date.now()), generation: 0, failed: false, retry: false, pending: false, fresh: false, next: 0 }))
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const deadlines = new Set<ReturnType<typeof setTimeout>>()

  let rows: Item[] = []
  let previous: Snapshot[] = []
  function render() {
    const failed = boards.filter(b => b.failed).map(b => names[b.section])
    const busy = boards.some(b => b.pending)
    const snapshots = boards.flatMap(b => b.snapshot ? [b.snapshot] : [])
    if (snapshots.length !== previous.length || snapshots.some((s, i) => s !== previous[i])) {
      previous = snapshots
      rows = snapshots.flatMap(s => s.rows)
    }
    let status = busy ? (rows.length ? '正在更新' : '读取中') : '等待更新'
    if (failed.length) status = `${failed.join('、')}刷新失败${rows.length ? ' · 保留当期数据' : ''}`
    else if (!busy && snapshots.length) {
      const updated = new Date(Math.min(...snapshots.map(s => s.received)))
      status = rows.length ? `${updated.toLocaleTimeString('zh-CN', { hour12: false })} 更新` : '本期暂无报价'
    }
    publish(rows, busy, status)
  }

  async function load(board: typeof boards[number], fresh: boolean) {
    const started = Date.now()
    const generation = ++board.generation
    board.pending = true
    board.retry = false
    let deadline: ReturnType<typeof setTimeout> | undefined
    try {
      const timeout = new Promise<never>((_, reject) => {
        deadline = setTimeout(() => reject(Error('市场请求超时')), 18_000)
        deadlines.add(deadline)
      })
      const data = await Promise.race([read(board.section, fresh), timeout])
      if (stopped || generation !== board.generation) return
      const snapshot: Snapshot = parseBoard(board.section, data, lookup, started, Date.now())
      board.snapshot = snapshot
      board.reset = snapshot.expires
      board.failed = false
      saveBoard(board.section, snapshot)
    } catch (error) {
      if (stopped || generation !== board.generation) return
      // A pre-reset response may arrive just after the boundary. Retry it once.
      if (error instanceof PeriodEnded && !board.failed) board.retry = true
      board.failed = true
    } finally {
      if (deadline !== undefined) {
        clearTimeout(deadline)
        deadlines.delete(deadline)
      }
      if (!stopped && generation === board.generation) {
        board.pending = false
        board.next = Date.now() + (board.retry ? 20_000 : interval)
        tick()
      }
    }
  }

  function tick(manual = false) {
    if (stopped) return
    clearTimeout(timer)
    const now = Date.now()
    let wake = Infinity
    for (const board of boards) {
      const hit = board.snapshot
      // 未拿到过报价也要准点刷新。换期请求接管该板块，旧请求不再写缓存。
      const reset = now >= (hit?.expires ?? board.reset) || !!hit && now < hit.received
      if (reset) {
        board.generation++
        board.fresh = board.section === 'crops'
        board.reset = nextReset(board.section, now)
        board.pending = false
        board.failed = false
        board.snapshot = undefined
        saveBoard(board.section)
        board.next = 0
      }
      // 暂停轮询后仅保留当期缓存的失效计时，不从超时、重试或换期路径发起请求。
      if (!board.pending && (manual || (active && now >= board.next))) {
        void load(board, manual || board.fresh)
        board.fresh = false
      }
      if (active && !board.pending) wake = Math.min(wake, board.next)
      if (active || board.snapshot) wake = Math.min(wake, board.snapshot?.expires ?? board.reset)
    }
    if (Number.isFinite(wake)) timer = setTimeout(tick, Math.max(0, wake - Date.now()))
    render()
  }
  tick()
  return {
    setMinutes(value: number) {
      const previous = interval
      interval = value * 60_000
      for (const board of boards) {
        if (!board.pending && board.next && !board.retry) {
          board.next += interval - previous
        }
      }
      tick()
    },
    refresh() { if (!boards.some(b => b.pending)) tick(true) },
    pause() { active = false; tick() },
    resume() { active = true; tick() },
    stop() {
      stopped = true
      clearTimeout(timer)
      deadlines.forEach(handle => clearTimeout(handle))
      deadlines.clear()
    },
  }
}
