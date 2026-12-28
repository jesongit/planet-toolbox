import type { Item } from './catalog-core.ts'

export type AtlasSort = 'default' | 'region' | `${'quality' | 'name' | 'progress' | 'stamina'}_${'asc' | 'desc'}`

// 从整个分类决定可选项，避免切换进度筛选后排序项消失。
export function atlasSorts(items: Item[]) {
  const options: Partial<Record<AtlasSort, string>> = { default: '默认排序' }
  if (items.some(item => item.qualityRank !== undefined)) {
    options.quality_desc = '品质降序'
    options.quality_asc = '品质升序'
  }
  options.name_asc = '名称 A–Z'
  options.name_desc = '名称 Z–A'
  if (items.some(item => item.creature?.region)) options.region = '按地区'
  if (items.some(item => item.max > 0)) {
    const kind = items[0].kind
    const label = kind === 'achievements' ? '进度' : kind === 'creatures' || kind === 'cooking' ? '星级' : ''
    options.progress_desc = label ? label + '降序' : '已标记优先'
    options.progress_asc = label ? label + '升序' : '未标记优先'
  }
  if (items.some(item => Number.isFinite(item.stamina))) {
    options.stamina_desc = '体力降序'
    options.stamina_asc = '体力升序'
  }
  return options
}

const byName = new Intl.Collator('zh-CN-u-co-pinyin', { numeric: true })

export function sortAtlas(items: Item[], order: AtlasSort, valueOf: (item: Item) => number) {
  if (order === 'default') return items
  const direction = order.endsWith('_asc') ? 1 : -1
  if (order === 'name_asc' || order === 'name_desc') {
    return [...items].sort((a, b) => direction * byName.compare(a.name, b.name))
  }
  if (order === 'region') {
    return [...items].sort((a, b) => {
      const left = a.creature?.region, right = b.creature?.region
      return left && right ? byName.compare(left, right) : Number(!left) - Number(!right)
    })
  }
  function score(item: Item) {
    if (order === 'quality_asc' || order === 'quality_desc') return item.qualityRank
    if (order === 'stamina_asc' || order === 'stamina_desc') return Number.isFinite(item.stamina) ? item.stamina : undefined
    // 成就按已完成档位的比例比较。不可标记的条目不当作零进度。
    return item.max ? valueOf(item) / item.max : undefined
  }
  // 双向排序均把缺少数据的条目放在末尾，同值保留原图鉴顺序。
  return [...items].sort((a, b) => {
    const left = score(a), right = score(b)
    if (left === undefined || right === undefined) return Number(left === undefined) - Number(right === undefined)
    return direction * (left - right)
  })
}
