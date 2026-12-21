import { cropPeriod, shopPeriod } from '../offline/functions/period.ts'
import { cachedBoard, parseBoard, PeriodEnded, saveBoard, sections, type Section, type Snapshot, type Lookup } from './market-data.ts'
import type { Item } from './model.ts'

type Read = (section: Section, fresh: boolean) => Promise<unknown>
type Publish = (rows: Item[], busy: boolean, status: string) => void
const names = { crops: '菜市', consignments: '寄售', shop: '商店' }
const interval = (section: Section, minutes: number) => (section === 'shop' ? Math.max(10, minutes) : minutes) * 60_000

function retryDelay(header: unknown, now: number) {
  if (typeof header !== 'string') return 0
  const delay = /^\d+$/.test(header) ? Number(header) * 1000 : Date.parse(header) - now
  return Number.isFinite(delay) ? Math.max(0, delay) : 0
}

// Each board owns its retry and expiry. A slow shop must not delay the crop reset.
export function startMarket(read: Read, lookup: Lookup, publish: Publish, minutes = 5, active = true) {
  let lastManual = -Infinity
  const nextReset = (section: Section, now: number) => Date.parse((section === 'crops' ? cropPeriod : shopPeriod)(now).resetAt)
  const boards = sections.map(section => {
    const now = Date.now()
    const snapshot = cachedBoard(section, lookup, now)
    return { section, snapshot, reset: nextReset(section, now), generation: 0, failed: false, reason: '',
      retry: false, pending: false, fresh: false, limitedUntil: 0, strikes: 0,
      next: snapshot ? snapshot.received + interval(section, minutes) : 0 }
  })
  let stopped = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const deadlines = new Set<ReturnType<typeof setTimeout>>()

  let rows: Item[] = []
  let previous: Snapshot[] = []
  function render() {
    const now = Date.now()
    const limited = boards.filter(b => b.limitedUntil > now)
    const failed = boards.filter(b => b.failed && !b.pending && b.limitedUntil <= now)
    const busy = boards.some(b => b.pending)
    const snapshots = boards.flatMap(b => b.snapshot ? [b.snapshot] : [])
    if (snapshots.length !== previous.length || snapshots.some((s, i) => s !== previous[i])) {
      previous = snapshots
      rows = snapshots.flatMap(s => s.rows)
    }
    let status = busy ? (rows.length ? '正在更新' : '读取中') : '等待更新'
    const messages: string[] = []
    if (failed.length) {
      messages.push(`${failed.map(b => names[b.section]).join('、')}刷新失败`)
      for (const board of failed) if (board.reason) messages.push(board.reason)
      // 空列表和其他频道的报价都不能说明本频道保留了可查的报价。
      const retained = failed.filter(b => b.snapshot?.rows.length && b.snapshot.received <= now && now < b.snapshot.expires)
      if (retained.length) {
        const source = retained.length === failed.length ? '' : retained.map(b => names[b.section]).join('、')
        messages.push(`${source}保留当期报价`)
      }
      const retrying = failed.filter(b => b.retry)
      if (active && retrying.length) {
        const source = retrying.length === failed.length ? '' : retrying.map(b => names[b.section]).join('、')
        messages.push(`${source}稍后重试`)
      }
    }
    if (limited.length) {
      const until = new Date(Math.min(...limited.map(b => b.limitedUntil)))
      messages.push(`${limited.map(b => names[b.section]).join('、')}限流 · ${until.toLocaleTimeString('zh-CN', { hour12: false })} 后重试`)
    }
    if (messages.length) status = messages.join(' · ')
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
    board.reason = ''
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
      board.strikes = 0
      saveBoard(board.section, snapshot)
    } catch (error) {
      if (stopped || generation !== board.generation) return
      if (board.section === 'consignments' && error && typeof error === 'object' && 'status' in error &&
          error.status === 400 && 'unsupportedView' in error && error.unsupportedView === true) {
        board.reason = '网站需更新后才能读取全部寄售'
      } else if (error === '市场数据过大') {
        board.reason = `${names[board.section]}数据过大`
      } else if (error && typeof error === 'object' && 'status' in error && error.status === 429) {
        const now = Date.now()
        const delay = retryDelay('retryAfter' in error ? error.retryAfter : null, now)
        const fallback = Math.min(3_600_000, interval(board.section, minutes) * 2 ** board.strikes++)
        board.limitedUntil = now + Math.max(delay, fallback)
      } else if (!board.failed) {
        // 同一期连续失败只补一次。仅接受原生确认已中断的传输和跨期响应，
        // 前端超时时原请求可能仍在进行，不能再发一个并行请求。
        board.retry = error instanceof PeriodEnded || !!error && typeof error === 'object' &&
          !('status' in error) && 'retryable' in error && error.retryable === true
      }
      board.failed = true
    } finally {
      if (deadline !== undefined) {
        clearTimeout(deadline)
        deadlines.delete(deadline)
      }
      if (!stopped && generation === board.generation) {
        board.pending = false
        board.next = Date.now() + (board.retry ? 20_000 : interval(board.section, minutes))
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
        board.retry = false
        board.snapshot = undefined
        saveBoard(board.section)
        board.next = 0
      }
      // 暂停轮询后仅保留当期缓存的失效计时，不从超时、重试或换期路径发起请求。
      if (!board.pending && now >= board.limitedUntil && (manual || (active && now >= board.next))) {
        void load(board, manual || board.fresh)
        board.fresh = false
      }
      if (active && !board.pending) wake = Math.min(wake, Math.max(board.next, board.limitedUntil))
      if (active || board.snapshot) wake = Math.min(wake, board.snapshot?.expires ?? board.reset)
    }
    if (Number.isFinite(wake)) timer = setTimeout(tick, Math.min(2_147_483_647, Math.max(0, wake - Date.now())))
    render()
  }
  tick()
  return {
    setMinutes(value: number) {
      for (const board of boards) {
        if (!board.pending && board.next && !board.retry) {
          board.next += interval(board.section, value) - interval(board.section, minutes)
        }
      }
      minutes = value
      tick()
    },
    refresh() {
      const now = Date.now()
      if (boards.some(b => b.pending) || (now >= lastManual && now - lastManual < 5000)) return
      lastManual = now
      tick(true)
    },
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
