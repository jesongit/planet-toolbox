import { journal } from './runtime-data.ts'
import type { creatureDetails } from './data/creature.ts'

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
  kind: 'creatures' | 'cooking' | 'neighbors' | 'furniture' | 'appearance' | 'achievements' | 'crops' | 'flowers' | 'hybrids' | 'other' | 'islands' | 'market'
  section?: 'plants' | 'clothing' | 'appearance' | 'crops' | 'consignments' | 'shop'
  extra?: string
  uid?: string
  location?: string
  nick?: string
  quotePrice?: string
  targets?: number[]
  outsideCodex?: boolean
  productId?: number
  fruitId?: number
  seedId?: number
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
  qualityRank?: number
  creature?: ReturnType<typeof creatureDetails>
  options?: string[]
  stamina?: number
  slots?: RecipeSlot[]
}

export function ratingBadge(item: Item, value?: number) {
  if (item.max !== 4 || (value !== 3 && value !== 4)) return
  const label = item.kind === 'creatures' ? 'MAX' : item.kind === 'cooking' ? '完美' : undefined
  if (label) return { label, next: value === 3 ? 4 : 0 }
}

const limits: Record<string, Record<string, number>> = journal.limits
export function journalMax(key: string): number | undefined {
  const separator = key.indexOf(':')
  const kind = key.slice(0, separator)
  const id = key.slice(separator + 1)
  if (separator > 0 && Object.hasOwn(limits, kind) && Object.hasOwn(limits[kind], id)) return limits[kind][id]
}
export function journalEntries() {
  return Object.entries(limits).flatMap(([kind, group]) => Object.entries(group).map(([id, max]) =>
    ({ kind, id, key: `${kind}:${id}`, max })))
}
const furnitureAliases: Record<string, string> = journal.furnitureAliases
export function journalKey(key: string) {
  return Object.hasOwn(furnitureAliases, key) ? furnitureAliases[key] : key
}
// 仅有分类的别名沿用正式条目展示，含独立配方或来源的记录仍保留。
const categoryAliases = new Set(journal.categoryAliases)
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
