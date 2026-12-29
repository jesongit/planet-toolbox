import { islands } from './islands.ts'
import { hybridRoutes } from './hybrid-routes.ts'
import { items as catalog } from './runtime-data.ts'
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
  const friend = row.friend
  const dislikes = friend ? ['不喜欢 反感', ...friend.dislike.map(x => x.name), ...friend.dislikeTags].join(' ') : undefined
  const words = [row.words, ...info, ...(options ?? [])].join(' ').toLowerCase()
  const corrected = row.name.includes('茄') ? syllablesOf(row.name) : undefined
  return { ...row, words, slots, options, dislikes,
    initials: corrected?.map(s => s[0]).join('') ?? row.initials,
    spelling: corrected?.join('') ?? row.spelling }
})
export const items: Item[] = entries
export const displayItems = items.filter(item => displayKey(item.key) === item.key)
// 星屿、杂交路线参与全局搜索与固定清单，不写入图鉴识别词表或星级手账。
const islandEntries: Entry[] = islands.map(({ id, name, words, area, region }) => ({
  key: `islands:${id}`, id: String(id), name, words, kind: 'islands', max: 0,
  info: [area, region], icon: '', initials: '', spelling: '',
}))
export const routes = hybridRoutes(items)
export const hybridSpecies = [...new Set(routes.map(route => route.species))]
const hybridEntries: Entry[] = hybridSpecies.map(id => {
  const goals = routes.filter(route => route.species === id).map(route => route.result)
  const syllables = syllablesOf(id)
  return {
    key: `hybrids:${id}`, id, name: `${id}杂交路线`, kind: 'hybrids', max: 0,
    info: [goals.map(goal => goal.name).join('、')], icon: goals[0].icon,
    initials: syllables.map(s => s[0]).join(''), spelling: syllables.join(''), words: '',
  }
})
export const searchableItems = [...displayItems, ...islandEntries, ...hybridEntries]
const allEntries = [...entries, ...islandEntries, ...hybridEntries]
export function search(query: string, market: Entry[] = []): Item[] {
  return searchEntries(query, market, allEntries)
}
