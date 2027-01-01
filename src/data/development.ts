// 仅 Node 测试和 Vite 开发服务器读取，正式构建在解析这些依赖前替换本模块。
import garden from '../../offline/data/gardening.json' with { type: 'json' }
import items from '../../.catalog/items.json' with { type: 'json' }
import journal from '../../.catalog/journal.json' with { type: 'json' }
import recognition from '../../.catalog/recognition.json' with { type: 'json' }
import market from '../../.catalog/market.json' with { type: 'json' }
import atlas from '../../offline/islands/atlas.json' with { type: 'json' }
import type { RecipeSlot } from '../catalog-core.ts'
import type { Entry } from '../catalog-search.ts'

// 大型 JSON 的行类型可能退化为 any[]。索引里的食材槽以 key 引用共享选项。
type CatalogSlot = Omit<RecipeSlot, 'choices' | 'defaultIndex'> & { key: string }
type CatalogRow = Omit<Entry, 'slots'> & { slots?: CatalogSlot[] }
const form:Record<string,string> = { 丰硕:'giant', 奇异:'alien', 普通:'normal', 瘦小:'small' }
const plants = {
  'plants/crops.json': garden.crops.map(c => ({ id:c.seedId, name:c.seedName, ...c.codexGrowth })),
  'plants/variants.json': garden.crops.flatMap(c => c.variants.map(v => ({
    id:v.plantId, fruitId:v.fruitId, seedId:c.seedId, formCode:v.rankCode === 'top' ? 'king' : form[v.form], mutation:v.mutation,
  }))),
}
export default { plants, items: { ...items, rows: items.rows as CatalogRow[] }, journal, recognition, market, atlas }
