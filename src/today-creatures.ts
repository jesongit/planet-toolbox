import { invoke, isTauri } from '@tauri-apps/api/core'
import { getCurrentScope, onScopeDispose } from 'vue'
import { dailyPeriod } from './daily.ts'

type Entry = { name: string; stars: number }
export type TodayCreatures = { day: number; entries: Entry[] }
let index: Map<string, string> | undefined
export async function creatureNames() {
  if (!index) {
    const { items } = await import('./recognition-items.ts')
    index = new Map(items.filter(item => item.kind === 'creatures').map(item => [item.key, item.name]))
  }
  return index
}

// 与每日任务共用北京时间 06:00 换日。原生浮窗以该日期距 Unix 纪元的天数为键。
function today(now = Date.now()) {
  const { period, resetAt } = dailyPeriod(now)
  return { day: Date.parse(period) / 86400000, resetAt: Date.parse(resetAt) }
}

export function readToday(value: TodayCreatures | undefined): TodayCreatures | undefined {
  if (value === undefined) return
  if (!value || !Number.isSafeInteger(value.day) || !Array.isArray(value.entries)) throw Error('生物统计格式异常')
  const seen = new Set<string>()
  for (const entry of value.entries) {
    if (!entry || typeof entry.name !== 'string' || !entry.name.trim() || seen.has(entry.name)
      || !Number.isInteger(entry.stars) || entry.stars < 1 || entry.stars > 4) throw Error('生物统计条目异常')
    seen.add(entry.name)
  }
  if (value.day === today().day) return value
}

// 只比较本次排队写入前后的手账。降星和清除不撤销此前获得的最高星。
export function addCreatures(saved: TodayCreatures | undefined, before: Record<string, number>, after: Record<string, number>, creatures: ReadonlyMap<string, string>) {
  const gains = new Map<string, number>()
  for (const [key, stars] of Object.entries(after)) {
    if (stars <= (before[key] ?? 0)) continue
    const name = creatures.get(key)
    if (!name) continue
    const best = Math.max(gains.get(name) ?? 0, stars)
    gains.delete(name)
    gains.set(name, best)
  }
  if (!gains.size) return {}
  const { day } = today()
  const entries = saved?.day === day ? saved.entries : []
  const rest = entries.filter(({ name, stars }) => {
    const gained = gains.get(name)
    if (gained === undefined) return true
    gains.set(name, Math.max(stars, gained))
    return false
  })
  const recent = Array.from(gains, ([name, stars]) => ({ name, stars })).reverse()
  return { todayCreatures: { day, entries: [...recent, ...rest] } }
}

export function creatureIsland() {
  if (!isTauri()) return () => {}
  let saved: TodayCreatures | undefined
  let timer: number | undefined
  let initialized = false
  let disposed = false
  let sentDay: number | undefined
  let queue = Promise.resolve()
  const scoped = !!getCurrentScope()
  function sync(changed = false) {
    if (disposed || !initialized) return
    const now = Date.now()
    const { day, resetAt } = today(now)
    if (scoped) {
      window.clearTimeout(timer)
      timer = window.setTimeout(refresh, Math.max(1, resetAt - now))
    }
    if (!changed && day === sentDay) return
    const entries = saved?.day === day ? saved.entries : []
    sentDay = day
    // 保序发送，浮窗故障不能把已落盘的手账误报为保存失败。
    queue = queue.then(() => invoke<void>('island_creatures', { day, entries })).catch(() => { sentDay = undefined })
  }
  function refresh() { sync() }
  if (scoped) {
    window.addEventListener('focus', refresh)
    document.addEventListener('visibilitychange', refresh)
    onScopeDispose(() => {
      disposed = true
      window.clearTimeout(timer)
      window.removeEventListener('focus', refresh)
      document.removeEventListener('visibilitychange', refresh)
    })
  }
  return (value?: TodayCreatures) => {
    initialized = true
    saved = value
    sync(true)
  }
}
