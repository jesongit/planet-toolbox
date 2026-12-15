import { islands } from './islands.ts'
import catalog from '../.catalog/items.json' with { type: 'json' }
import { displayKey, type Item, type RecipeSlot } from './catalog-core.ts'
import { search as searchEntries, syllablesOf, type Entry } from './catalog-search.ts'

export * from './catalog-core.ts'
export { indexMarket } from './catalog-search.ts'

export const cookingBonuses = catalog.cookingBonuses
const rules: Record<string, RecipeSlot['choices']> = catalog.rules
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
export const displayItems = items.filter(item => displayKey(item.key) === item.key)
// 星屿参与全局搜索与固定清单，不写入图鉴识别词表或星级手账。
const islandEntries: Entry[] = islands.map(({ id, name, words, area, region }) => ({
  key: `islands:${id}`, id: String(id), name, words, kind: 'islands', max: 0,
  info: [area, region], icon: '', initials: '', spelling: '',
}))
export const searchableItems = [...displayItems, ...islandEntries]
const allEntries = [...entries, ...islandEntries]
export function search(query: string, market: Entry[] = []): Item[] {
  return searchEntries(query, market, allEntries)
}
