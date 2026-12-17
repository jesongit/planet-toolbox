import type { Item } from './model'

type Friend = NonNullable<Item['friend']>
export type Gift = Friend['like'][number]
export type Recommendation = Gift & { matched?: string[] }

// 词条表按图鉴键索引。菜肴取成品、花卉取花材，颜色取物品配置，不能从品质或名称推断。
export function recommendGifts(friend: Friend, candidates: Item[], tags: Record<string, string[]>, resolve: (gift: Gift) => Item | undefined) {
  const favorites = [...friend.like].sort((a, b) => (b.affinity ?? 0) - (a.affinity ?? 0))
  const result: Recommendation[] = [...favorites]
  const likes = [...new Set(friend.likeTags)]
  if (likes.length < 2) return result
  const excluded = new Set([...favorites, ...friend.dislike].map(gift => resolve(gift)?.key))
  const dislikes = new Set(friend.dislikeTags)
  const matches: (Gift & { affinity: number; matched: string[] })[] = []
  for (const item of candidates) {
    const labels = tags[item.key]
    if (!labels || excluded.has(item.key) || labels.some(tag => dislikes.has(tag))) continue
    const matched = likes.filter(tag => labels.includes(tag))
    if (matched.length >= 2) matches.push({ id: Number(item.id), name: item.name, affinity: matched.length, matched })
  }
  // 同名外观可能有多个穿戴编号，列表只展示得分最高的一件。
  const seen = new Set(favorites.map(g => g.name))
  for (const entry of matches.sort((a, b) => b.affinity - a.affinity)) {
    if (seen.has(entry.name)) continue
    seen.add(entry.name)
    result.push(entry)
  }
  return result
}

const categories = [
  ['other', '采集物'], ['flowers', '花卉'], ['cooking', '菜肴'], ['appearance', '服饰'], ['furniture', '家具'],
] as const

// 先分组再截取预览，避免大量家具挤掉其他种类。组内沿用原来的偏爱和好感排序。
export function groupGifts(list: Recommendation[], resolve: (gift: Gift) => Item | undefined) {
  const groups = categories.map(([kind, label]) => ({ kind, label, entries: [] as Recommendation[] }))
  for (const entry of list) {
    const kind = resolve(entry)?.kind
    const group = groups.find(g => g.kind === kind) ?? groups[0]
    group.entries.push(entry)
  }
  return groups.filter(g => g.entries.length)
}

export function indexGifts(items: Item[], seedIcon: string) {
  const byName = new Map<string, Item[]>()
  for (const item of items) {
    if (item.friend || item.targets) continue
    const group = byName.get(item.name) ?? []
    group.push(item)
    byName.set(item.name, group)
  }
  // 种子没有单独的收集条目，沿用成熟植株的生长链，不加入识别词库。
  const chain = byName.get('迎客松')?.find(x => x.id === '50366')?.info.find(x => x.startsWith('迎客松种子 →'))
  if (chain && !byName.has('迎客松种子')) byName.set('迎客松种子', [{
    id: '50367', key: 'other:50367', name: '迎客松种子', kind: 'other', max: 0,
    icon: seedIcon, info: ['环境植物 · 树木种子', chain],
  }])
  return ({ id, name }: Gift) => {
    const matches = byName.get(name) ?? []
    // 菜肴和服饰的礼物编号与图鉴编号不同，仅在名称唯一时回退。
    return matches.find(item => item.id === String(id)) ?? (matches.length === 1 ? matches[0] : undefined)
  }
}
