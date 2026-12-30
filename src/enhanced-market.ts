import type { Profile } from './shop-publish.ts'
import type { Item } from './catalog-core.ts'
import { cropPeriod, shopPeriod } from '../offline/functions/period.ts'
import { isCommonShopItem } from './shop-filter.ts'

export const channels = { crops: '菜价', shop: '格连商店商品', consignments: '寄售架物品' }
export type Channel = keyof typeof channels
export type Settings = Record<Channel, boolean>
export type Slot = { key: string; itemId: number; quantity: number; price: number; state: number; shiny: boolean }
export type World = {
  playerUid: string
  profile: Omit<Profile, 'starCode'> & { starCode?: string }; visiting: boolean; gather: boolean | null; goods: [number, number][]
  prices: [number, number][] | null; slots: Slot[] | null
}
export type WorldReceipt = { ids: string[]; ownerUid?: string; starCode?: string } | { error: string }
type Crop = { cropId: number; price: number }
type Listing = { itemId: number; quantityMin: number; quantityMax: number; priceMin: number; priceMax: number; shiny: boolean }
export type Request = { body: { period: string } } & (
  | { channel: 'crops'; body: { entries: Crop[]; confirmReplace: boolean } }
  | { channel: 'shop'; body: { items: { itemId: number; inside: boolean }[] } }
  | { channel: 'consignments'; body: { entries: Listing[] } }
  | { channel: 'sold'; id: string; soldItemId: number }
)
type Lookup = (section: Channel, id: string) => { price?: number | null } | undefined
type Receipt = { key: string; id: string }
export type History = { day: string; sent: Receipt[] }
export const receiptsKey = 'xingjian.toolbox.enhanced.v1.receipts'

// 先保留全部待核对项，再按原顺序核对回执。可查看的上传记录独立保存，不能用它决定是否重发。
export async function relayMarket(cache: History, todo: ReturnType<typeof uploads>['todo'],
  send: () => Promise<WorldReceipt[]>, record: (results: WorldReceipt[]) => void) {
  if (!todo.length) return []
  function save() {
    try { localStorage.setItem(receiptsKey, JSON.stringify(cache)) }
    catch { throw 'storage' }
  }
  const original = cache.sent.length
  const pending = todo.map(({keys}) => keys.map(key => ({key,id:''})))
  cache.sent.push(...pending.flat())
  save()
  let results: WorldReceipt[]
  try {
    const replies = await send()
    results = todo.map(({request}, i) => {
      const reply = replies?.[i]
      if (reply && typeof reply === 'object') {
        if ('error' in reply && typeof reply.error === 'string') return { error:reply.error }
        if (!('error' in reply) && Array.isArray(reply.ids) && reply.ids.every(id => typeof id === 'string')) {
          const { ids, ownerUid, starCode } = reply
          return request.channel !== 'sold' && typeof ownerUid === 'string' && typeof starCode === 'string'
            ? { ids, ownerUid, starCode } : { ids }
        }
      }
      return { error:'unknown' }
    })
  } catch (error) {
    try {
      if (error !== 'unknown' && error !== 'timeout') {
        cache.sent.length = original
        save()
      }
    } finally {
      record(todo.map(() => ({ error:typeof error === 'string' ? error : 'failed' })))
    }
    throw error
  }
  cache.sent.length = original
  results.forEach((result, i) => {
    if ('ids' in result) pending[i].forEach((entry,j) => entry.id = result.ids[j] ?? '')
    else if (result.error !== 'unknown' && result.error !== 'timeout') return
    cache.sent.push(...pending[i])
  })
  try { save() } finally { record(results) }
  return results
}

export function publicationProfile(world: World, boundUid = world.profile.uid) {
  const { uid, nick, starCode = '' } = world.profile
  if (!/^\d{1,20}$/.test(uid) || !nick.trim()) throw 'profile'
  if (world.visiting || uid !== boundUid || starCode === '') return { uid, nick }
  if (!/^[A-Z0-9]{8}$/.test(starCode)) throw 'code'
  return { uid, nick, starCode }
}
export function readSettings(raw: string | null): Settings {
  const saved = JSON.parse(raw ?? '{}')
  return { crops: saved.crops !== false, shop: saved.shop !== false, consignments: saved.consignments !== false }
}
export function history(raw: string | null, now: number): History {
  const day = shopPeriod(now).period
  if (!raw) return { day, sent: [] }
  const prev = JSON.parse(raw)
  if (!Array.isArray(prev?.sent) || !prev.sent.every((x: Receipt) => typeof x?.key === 'string' && typeof x.id === 'string')) throw Error('回执记录损坏')
  return prev.day === day ? prev : { day, sent: [] }
}

// 旧版商店键含常驻商品。只在比较时排除它们，原有已确认和待核对记录继续防重。
function receiptKey(key:string) {
  if (!key.startsWith('[')) return key
  try {
    const parts = JSON.parse(key)
    if (Array.isArray(parts) && parts.length === 3 && Array.isArray(parts[2])
      && parts[2].every(Number.isSafeInteger) && parts[2].some(isCommonShopItem)) {
      return JSON.stringify([parts[0], parts[1], parts[2].filter((id:number) => !isCommonShopItem(id))])
    }
  } catch { /* 无法辨认的键保持原样 */ }
  return key
}

export function uploads(world: World, items: Item[], lookup: Lookup, now: number, cache: History, enabled = readSettings(null), boundUid = world.profile.uid) {
  const profile = publicationProfile(world, boundUid)
  const { uid } = profile
  const period = shopPeriod(now).period, crop = cropPeriod(now).period
  const todo: { request: Request; keys: string[] }[] = []
  const seen = new Map(cache.sent.map(x => [receiptKey(x.key), x.id]))
  const seeds = new Map(items.filter(i => i.kind === 'crops' && i.fruitId && i.seedId).map(i => [i.fruitId!, i.seedId!]))
  const quotes = new Map<number, number>()
  const ambiguous = new Set<number>()
  for (const [fruit, price] of world.prices ?? []) {
    const id = seeds.get(fruit)
    if (!id || !lookup('crops', String(id)) || price <= 0) continue
    if (quotes.has(id) && quotes.get(id) !== price) ambiguous.add(id)
    quotes.set(id, price)
  }
  const entries = [...quotes].filter(([id]) => !ambiguous.has(id)).map(([cropId, price]) => ({ cropId, price }))
  // 个人备忘折扣与店内正常货位可能同编号。先核对正常价格，再按编号去重，不看剩余数量。
  const stock = new Set(world.goods.filter(([id,price]) =>
    price > 0 && lookup('shop', String(id))?.price === price).map(([id]) => id))
  const goods = [...stock].filter(id => !isCommonShopItem(id)).sort((a,b) => a-b)
  const skippedCommon = enabled.shop ? stock.size - goods.length : 0
  function add(request: Request, keys: string[]) {
    const { channel } = request
    if (!enabled[channel === 'sold' ? 'consignments' : channel]) return
    if (keys.length && keys.every(key => !seen.has(key))) todo.push({ request, keys })
  }
  if (entries.length) add({ channel:'crops', body:{ period: crop, entries, confirmReplace: !world.visiting && uid === boundUid } },
    [JSON.stringify([uid, crop, entries])])
  if (goods.length) add({ channel:'shop', body:{ period, items: goods.map(itemId => ({ itemId, inside: true })) } },
    [JSON.stringify([uid, period, goods])])
  const live = new Map<string, Slot>()
  const creatures = new Map<string, Slot>()
  const species = new Set(items.filter(i => i.kind === 'creatures').map(i => Number(i.id)))
  for (const slot of world.slots ?? []) {
    const key = [uid,slot.key,slot.itemId,slot.price].join('/')
    const id = seen.get(key)
    if (slot.state === 2 && slot.quantity === 0 && id) {
      // Only retire a matching receipt issued to this toolbox, never infer a sale from an absent rack.
      add({ channel:'sold', body:{ period }, id, soldItemId:slot.itemId }, ['sold/' + id])
    }
    if (slot.state !== 1 || slot.quantity <= 0 || slot.price <= 0 || slot.itemId <= 0 || !lookup('consignments', String(slot.itemId)) || seen.has(key)) continue
    const group = species.has(slot.itemId) ? creatures : live
    group.set(key,slot)
  }
  // 生物货位只有物种和焕彩状态，未提供个体体长与星级。分组核对回执，单个分组未通过时不影响其他货位。
  for (const group of [live, creatures]) {
    const rows = [...group]
    for (let i = 0; i < rows.length; i += 30) {
      const batch = rows.slice(i,i+30)
      add({ channel:'consignments', body:{ period, entries: batch.map(([,s]) => ({
        itemId: s.itemId, quantityMin: s.quantity, quantityMax: s.quantity, priceMin: s.price, priceMax: s.price,
        shiny: s.shiny,
      })) } }, batch.map(([key]) => key))
    }
  }
  // 售罄物品编号仅用于本机回看，发给 Bot 的仍只有原回执和时段。
  const parts = todo.map(({request}) => ({ channel:request.channel, ...request.body,
    ...(request.channel === 'sold' ? {id:request.id} : {}) }))
  return { body: { profile, parts }, todo, entries, goods, skippedCommon, available: world.slots?.filter(s => s.state === 1 && s.quantity > 0).length }
}
