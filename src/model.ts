import pinyin from 'tiny-pinyin'
import catalog from '../.catalog/items.json' with { type: 'json' }

import directory from '../.catalog/market.json' with { type: 'json' }

type Product = { name: string; icon: string; price?: number | null }
export function marketItem(section: keyof typeof directory, id: string): Product | undefined {
  const group: Record<string, Product> = directory[section]
  return Object.hasOwn(group, id) ? group[id] : undefined
}

export const cookingBonuses = catalog.cookingBonuses
type Ingredient = { itemId: number; name: string; source: string; candidate: boolean; price?: number; buyback?: number }
export type RecipeSlot = {
  slot: number
  qty: number
  label: string
  fixed: boolean
  recommendedId: number | null
  choices: Ingredient[]
  defaultIndex: number
}

export type Item = {
  kind: 'creatures' | 'cooking' | 'neighbors' | 'furniture' | 'appearance' | 'achievements' | 'crops' | 'flowers' | 'other' | 'market'
  section?: 'plants' | 'clothing' | 'appearance' | 'crops' | 'consignments' | 'shop'
  extra?: string
  uid?: string
  location?: string
  nick?: string
  quotePrice?: string
  targets?: number[]
  friend?: {
    birthday: string
    like: { id: number; name: string; affinity?: number }[]
    dislike: { id: number; name: string }[]
    likeTags: string[]
    dislikeTags: string[]
  }
  copy?: string
  offers?: Item[]
  parts?: Item[]
  key: string
  id: string
  name: string
  info: string[]
  max: number
  icon: string
  options?: string[]
  stamina?: number
  slots?: RecipeSlot[]
}
type Entry = Item & { initials: string; spelling: string; words: string; dislikes?: string }
// tiny-pinyin 默认将「茄」读作 jiā，食材和菜名使用 qié。
function syllablesOf(name: string) {
  return name.split(/(茄)/).filter(Boolean).flatMap(part => part === '茄' ? ['qie'] : pinyin.convertToPinyin(part, ' ', true).split(' '))
}
const rules: Record<string, Ingredient[]> = catalog.rules
const entries: Entry[] = catalog.rows.map(({slots: rawSlots, ...row}) => {
  const slots = rawSlots?.map(({ key, ...slot }) => {
    const choices = rules[key]
    const recommended = choices.findIndex(choice => choice.itemId === slot.recommendedId)
    return { ...slot, choices, defaultIndex: choices.length ? Math.max(0, recommended) : -1 }
  })
  const options = slots?.map(slot => {
    const names = [...new Set(slot.choices.map(choice => choice.name))].join('、')
    return `${slot.label}　${names || '暂无候选'}`
  })
  const info = row.info.filter(line => !line.startsWith('不喜欢'))
  const friend = (row as Item).friend
  const dislikes = friend ? ['不喜欢 反感', ...friend.dislike.map(x => x.name), ...friend.dislikeTags].join(' ') : undefined
  const words = [row.words, ...info, ...(options ?? [])].join(' ').toLowerCase()
  const corrected = row.name.includes('茄') ? syllablesOf(row.name) : undefined
  return { ...row, words, slots, options, dislikes,
    initials: corrected?.map(s => s[0]).join('') ?? row.initials,
    spelling: corrected?.join('') ?? row.spelling } as Entry
})
export const items: Item[] = entries
const furnitureAliases: Record<string, string> = catalog.furnitureAliases
export function journalKey(key: string) {
  return Object.hasOwn(furnitureAliases, key) ? furnitureAliases[key] : key
}
// 仅有分类的别名沿用正式条目展示，含独立配方或来源的记录仍保留。
const categoryAliases = new Set(items.filter(item => item.kind === 'furniture' && journalKey(item.key) !== item.key &&
  item.info.every(line => ['家具与装饰', '家具与装饰 · 家具', '家具'].includes(line))).map(item => item.key))
export function displayKey(key: string) {
  return categoryAliases.has(key) ? journalKey(key) : key
}
export function normalizeFurnitureMarks(marks: Record<string, number>) {
  const next = { ...marks }
  for (const [old, key] of Object.entries(furnitureAliases)) {
    if (marks[old]) next[key] = 1
    delete next[old]
  }
  return next
}

function score(row: Entry, term: string, negative: boolean) {
  const name = row.name.toLowerCase()
  if (name === term || row.id === term) return 100
  if (name.startsWith(term)) return 80
  if (name.includes(term)) return 70
  if (/^[a-z]+$/.test(term)) {
    if (row.initials === term || row.spelling === term) return 65
    if (row.initials.includes(term) || row.spelling.includes(term)) return 50
  }
  if (negative && row.kind === 'neighbors') return row.dislikes?.includes(term) ? 10 : 0
  return row.words.includes(term) ? 10 : 0
}

export const scopes = { all: '全部', market: '市场', life: '生物', cooking: '菜肴', furniture: '家具' } as const
export type Scope = keyof typeof scopes
export const scopeOrder = Object.keys(scopes) as Scope[]
export function inScope(item: Item, scope: Scope) {
  if (scope === 'life') return item.section === 'plants' || ['creatures', 'crops', 'flowers'].includes(item.kind)
  return scope === 'all' || scope === item.kind
}
export function pinsFirst(rows: Item[], fixed: string[]) {
  if (!fixed.length) return rows
  const keys = new Set(fixed)
  const pinned = new Map<string, Item>()
  const rest: Item[] = []
  for (const item of rows) {
    if (keys.has(item.key)) pinned.set(item.key, item)
    else rest.push(item)
  }
  return [...fixed.map(key => pinned.get(key)).filter((x): x is Item => !!x), ...rest]
}
// 先搜索每条报价，再合并同一市场的商品。玩家号查询会突出对应报价。
export function groupOffers(rows: Item[]) {
  const groups = new Map<string, Item>()
  const output: Item[] = []
  for (const item of rows) {
    if (item.kind !== 'market') { output.push(item); continue }
    const key = `market:${item.section}:${item.id}`
    const existing = groups.get(key)
    if (existing) existing.offers!.push(item)
    else {
      const group = { ...item, key, offers: [item] }
      groups.set(key, group)
      output.push(group)
    }
  }
  return output
}
// 速查按完整名称合并，保持首个命中位置。每个来源仍有自己的手账键和报价。
export function quickCards(matches: Item[]) {
  const groups = new Map<string, Map<string, Item>>()
  for (const item of matches) {
    if (!groups.has(item.name)) groups.set(item.name, new Map())
    groups.get(item.name)!.set(item.key, item)
  }
  return Array.from(groups.values(), group => {
    const parts = [...group.values()].sort((a,b) => Number(a.kind === 'market') - Number(b.kind === 'market'))
    return parts.length === 1 ? parts[0] : { ...parts[0], parts }
  })
}
export function indexMarket(rows: Item[]) {
  const syllables = new Map<string, string[]>()
  return rows.map(item => {
    if (!syllables.has(item.name)) syllables.set(item.name, syllablesOf(item.name))
    const parts = syllables.get(item.name)!
    const channel = item.section === 'crops' ? '菜市' : item.section === 'shop' ? '商店' : '寄售'
    const words = ['市场', channel, ...item.info, item.extra, item.copy].join(' ').toLowerCase()
    return { ...item, words, initials: parts.map(s => s[0]).join('').toLowerCase(), spelling: parts.join('').toLowerCase() }
  })
}
export function search(query: string, scope: Scope = 'all', market: Entry[] = []): Item[] {
  const text = query.normalize('NFKC').toLowerCase().trim()
  const pool = scope === 'market' ? market : scope === 'all' && market.length ? entries.concat(market) : entries
  if (!text) return pool.filter(item => inScope(item, scope))
  const terms = text.split(/\s+/)
  const ranked: { item: Item; rank: number }[] = []
  const negative = /不喜欢|反感/.test(text)
  for (const item of pool) {
    if (!inScope(item, scope)) continue
    let rank = 0
    for (const term of terms) {
      const points = score(item, term, negative)
      if (!points) { rank = 0; break }
      rank += points
    }
    if (!rank) continue
    const hit = negative && item.dislikes
      ? { ...item, info: [item.dislikes, ...item.info.filter(line => line !== item.dislikes)] }
      : item
    ranked.push({ item: hit, rank })
  }
  return ranked.sort((a, b) => b.rank - a.rank).map(x => x.item)
}
