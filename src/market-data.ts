import { cropPeriod, shopPeriod } from '../offline/functions/period.ts'
import type { CropPost, ShopPost, Publisher } from '../offline/functions/types.ts'
import type { ConsignmentInput } from '../offline/lib/consignment.ts'
import type { Item } from './model.ts'

export const sections = ['crops', 'consignments', 'shop'] as const
export type Section = typeof sections[number]
export type Lookup = (section: Section, id: string) => { name: string; icon: string; price?: number | null } | undefined
export type Snapshot = { received: number; expires: number; rows: Item[] }
type Listing = { id: string; period: string; profile: Publisher; entry: ConsignmentInput; updatedAt: number }
type Board = { now: string; period: string; resetAt: string; posts: (CropPost | ShopPost)[]; listings: Listing[] }
const labels = { crops: '菜市', consignments: '寄售', shop: '商店' }
const clock = new Intl.DateTimeFormat('zh-CN', { timeZone: 'Asia/Shanghai', hourCycle: 'h23', hour: '2-digit', minute: '2-digit' })

function positive(n: number) {
  if (!Number.isSafeInteger(n) || n <= 0) throw Error('市场数值异常')
  return n
}

function range(min: number, max: number) {
  if (positive(min) > positive(max)) throw Error('市场区间异常')
  return min === max ? String(min) : `${min}–${max}`
}

function consignment(entry: ConsignmentInput) {
  // 公开寄售板会返回明确的 0 碎钱单价，只有上下限均为数字 0 时才是这类报价。
  const price = entry.priceMin === 0 && entry.priceMax === 0 ? '0' : range(entry.priceMin, entry.priceMax)
  return [`单价 ${price}`, `×${range(entry.quantityMin, entry.quantityMax)}`,
    entry.stars && `${positive(entry.stars)}星`, entry.shiny && '焕彩',
    entry.sizeTag === 'max' ? 'MAX' : entry.sizeTag === 'min' ? 'MIN' : '',
    typeof entry.size === 'number' ? `尺寸 ${entry.size}` : ''].filter(Boolean).join(' · ')
}

const keyPrefix = (section: Section, id: string) => `market:${section}:${id}:`

function item(section: Section, id: string, key: string, detail: string, lookup: Lookup): Item {
  const local = lookup(section, id)
  return { kind: 'market', section, key, id, max: 0, name: local?.name ?? `${labels[section]} #${id}`,
    icon: local?.icon ?? '', info: [detail],
    // 当期匿名缓存和实时行情共用原有的报价明细格式。
    location: section === 'shop' ? detail.split(' · ')[0] : undefined,
    quotePrice: /(?:菜价|单价|参考价) (\d+(?:–\d+)?)/.exec(detail)?.[1] }
}

export class PeriodEnded extends Error {}

// Measure the remaining period on the server clock. Starting at request dispatch
// conservatively deducts transit time and also handles a skewed desktop clock.
export function parseBoard(section: Section, data: unknown, lookup: Lookup, started: number, received: number): Snapshot {
  const board = data as Board
  const server = Date.parse(board.now)
  const period = section === 'crops' ? cropPeriod(server) : shopPeriod(server)
  const expires = started + (Date.parse(period.resetAt) - server)
  if (board.period !== period.period || board.resetAt !== period.resetAt || received < started) throw Error('周期信息异常')
  if (expires <= received) throw new PeriodEnded()
  const rows = new Map<string, { row: Item; rank: number; time: number }>()
  function add(post: CropPost | ShopPost | Listing, number: number, detail: string, time: number, rank = 0) {
    if (post.period !== board.period || typeof post.id !== 'string' || !post.id) throw Error('无效市场记录')
    const id = String(positive(number))
    const key = keyPrefix(section, id) + post.id
    const previous = rows.get(key)
    if (previous && previous.time >= time) return
    const row = item(section, id, key, detail, lookup)
    const { uid, starCode, nick } = post.profile
    const player = typeof uid === 'string' && /^\d{1,20}$/.test(uid) ? uid : ''
    const code = typeof starCode === 'string' && /^[\w-]{1,32}$/.test(starCode) ? starCode : ''
    row.uid = player || undefined
    row.copy = code || undefined
    row.nick = typeof nick === 'string' ? nick.trim() || undefined : undefined
    row.extra = [row.nick, player, code, clock.format(positive(time))].filter(Boolean).join(' · ')
    rows.set(key, { row, rank, time })
  }
  if (section === 'consignments') {
    if (!Array.isArray(board.listings)) throw Error('寄售列表异常')
    for (const post of board.listings) add(post, post.entry.itemId, consignment(post.entry), post.updatedAt, post.entry.priceMin)
  } else {
    if (!Array.isArray(board.posts)) throw Error('市场列表异常')
    for (const post of board.posts) {
      if (section === 'crops' && 'entries' in post && Array.isArray(post.entries)) {
        for (const entry of post.entries) add(post, entry.cropId, `菜价 ${positive(entry.price)}`, entry.updatedAt, -entry.price)
      } else if (section === 'shop' && 'items' in post && Array.isArray(post.items)) {
        for (const entry of post.items) {
          const price = lookup(section, String(entry.itemId))?.price
          add(post, entry.itemId, (entry.inside ? '店内' : '店外') + (price == null ? '' : ` · 参考价 ${price} 碎钱`), entry.updatedAt)
        }
      } else throw Error('市场条目异常')
    }
  }
  const sorted = [...rows.values()].sort((a, b) => Number(a.row.id) - Number(b.row.id) || a.rank - b.rank || b.time - a.time)
  return { received, expires, rows: sorted.map(({ row }) => row) }
}

const cacheKey = (section: Section) => `toolbox.market.v1.${section}`

// Persist only anonymous quote data. Public contact details stay in memory.
export function saveBoard(section: Section, snapshot?: Snapshot) {
  try {
    if (!snapshot) return localStorage.removeItem(cacheKey(section))
    const { received, expires, rows } = snapshot
    // 全量寄售只存帖子 ID，恢复时补回重复的频道和商品前缀。
    const view = section === 'consignments' ? 'all' : undefined
    const quotes = rows.map(({ id, key, info }) => [id, view ? key.slice(keyPrefix(section, id).length) : key, info[0]])
    localStorage.setItem(cacheKey(section), JSON.stringify({ received, expires, view, rows: quotes }))
  } catch { /* Storage can be disabled or full. Keep serving live results. */ }
}

export function cachedBoard(section: Section, lookup: Lookup, now: number): Snapshot | undefined {
  try {
    const raw = localStorage.getItem(cacheKey(section))
    if (!raw) return
    const { received, expires, view, rows } = JSON.parse(raw)
    // 旧版缓存最多只有最近 200 条，不能用条数判断是否完整。
    if (section === 'consignments' && view !== 'all') throw Error('寄售缓存需更新')
    if (!Number.isSafeInteger(received) || !Number.isSafeInteger(expires) || received > now || now >= expires ||
        expires - received > 86_400_000 || !Array.isArray(rows)) throw Error('缓存过期')
    return { received, expires, rows: rows.map(([id, stored, detail]) => {
      if (typeof id !== 'string' || !/^\d+$/.test(id) || typeof stored !== 'string' || !stored || typeof detail !== 'string') {
        throw Error('缓存格式异常')
      }
      const prefix = keyPrefix(section, id)
      const key = section === 'consignments' ? prefix + stored : stored
      if (!key.startsWith(prefix)) throw Error('缓存格式异常')
      return item(section, id, key, detail, lookup)
    }) }
  } catch { saveBoard(section) }
}
