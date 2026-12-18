import assert from 'node:assert/strict'
import test from 'node:test'
import { buildCatalog } from '../src/data/catalog.mjs'

function fixture() {
  const official = [
    ['creatures', 1, 1], ['creatures', 2, 2], ['furniture', 3, 3], ['crop-variants', 7, 70],
    ['flowers', 8, 80], ['plants', 9, 9], ['materials', 10, 10],
  ].map(([category, entityId, entryId]) => ({ category, entityId, entryId }))
  return {
    'collection/official.json': official,
    'collection/entries.json': official.map(({ category, entryId: id }) => ({ id, category, suiteEntryId: id === 1 ? 94004 : 94007 })),
    'items/materials.json': [{ id: 80, name: '小花', image: 'f'.repeat(64) }],
    'items/furniture.json': [
      { id: 3, name: '竹椅', en: 'Chair', group: '家具与装饰', image: 'a'.repeat(64) },
      { id: 4, name: '竹椅', en: 'Chair', group: '家具与装饰' },
      { id: 5, name: '竹椅', en: 'Chair', image: 'b'.repeat(64) },
    ],
    'items/furniture-sets.json': [], 'items/appearance.json': [], 'items/appearance-sets.json': [],
    'creatures/species.json': [{ id: 1, name: '小鱼' }, { id: 2, name: '大鱼' }],
    'plants/crops.json': [{ id: 6, name: '小麦种子' }],
    'plants/variants.json': [{ id: 7, name: '小麦株', fruitId: 70, fruitName: '小麦', seedId: 6 }],
    'plants/flowers.json': [{ id: 8, name: '小花株', materialId: 80, materialName: '小花' }],
    'plants/gathering.json': [
      { id: 9, name: '竹子', category: '树木' }, { id: 10, name: '竹子', category: '木材' },
      { id: 11, name: '竹苗', category: '树木', obtain: '种植' }, { id: 70, name: '小麦', obtain: '采集' },
    ],
    'plants/chains.json': [], 'characters/neighbors.json': [],
    'economy/market.json': [{ id: 10, kind: 'item', qualityRank: 1 }],
    'economy/shops.json': { offers: [] }, 'economy/shop-details.json': { offers: [] },
    'cooking/prices.json': { ingredients: [], proficiencyBonuses: [] }, 'cooking/ingredients.json': [], 'cooking/recipes.json': [],
    'activities/achievements.json': [{ id: 12, name: '旅人', description: '开拓星图', tiers: [{ target: 1 }, { target: 2 }] }],
  }
}

test('生物维持套组顺序，保留同名识别候选及对应分区，星级与拼音可用', () => {
  const { items, recognition, journal } = buildCatalog(fixture())
  assert.deepEqual(recognition.slice(0, 2), [['creatures:2', '大鱼'], ['creatures:1', '小鱼']])
  assert.deepEqual(recognition.slice(-2), [['other:9', '竹子', 'plants'], ['other:10', '竹子']])
  assert.equal(items.rows[0].initials, 'dy')
  assert.equal(items.rows[0].spelling, 'dayu')
  assert.equal(journal.limits.creatures[2], 4)
  assert.equal(journal.limits.achievements[12], 2)
  assert.equal(items.rows.find(x => x.key === 'achievements:12').extra, undefined)
  assert.match(items.rows.at(-1).extra, /蓝色/)
})

test('植物展示果实和花材名，本机使用植株 ID，分享用正式收录 ID', () => {
  const { items, recognition, journal } = buildCatalog(fixture())
  assert.deepEqual(recognition.slice(-4, -2), [['crops:7', '小麦'], ['flowers:8', '小花']])
  assert.deepEqual(journal.codexAliases, { 70: 'crops:7', 80: 'flowers:8', 9: 'other:9', 10: 'other:10' })
  assert.deepEqual(journal.limits.other, { 9: 1, 10: 1 })
  assert.equal(items.rows.find(x => x.key === 'flowers:8').icon, `http://planetimg.localhost/${'f'.repeat(64)}`)
})

test('同名家具核对正式收录、英文名和图片，候选冲突时不合并', () => {
  const files = fixture()
  const { journal } = buildCatalog(files)
  assert.deepEqual(journal.furnitureAliases, { 'furniture:4': 'furniture:3' })
  assert.deepEqual(journal.categoryAliases, ['furniture:4'])
  assert.deepEqual(journal.limits.furniture, { 3: 1, 4: 0, 5: 1 })
  files['items/furniture.json'][1].en = 'Another chair'
  assert.deepEqual(buildCatalog(files).journal.furnitureAliases, {})
  files['items/furniture.json'][1].en = 'Chair'
  files['collection/official.json'].push({ category: 'furniture', entryId: 5, entityId: 5 })
  files['collection/entries.json'].push({ id: 5, category: 'furniture' })
  assert.deepEqual(buildCatalog(files).journal.furnitureAliases, {})
})

test('缺少关联、重复主键和分享编号冲突阻止安装', () => {
  const files = fixture()
  files['plants/crops.json'] = []
  assert.throws(() => buildCatalog(files), /缺少种子/)
  const duplicate = fixture()
  duplicate['creatures/species.json'].push({ id: 1, name: '新鱼' })
  assert.throws(() => buildCatalog(duplicate), /重复图鉴条目/)
  const collision = fixture()
  collision['collection/official.json'].find(x => x.category === 'flowers').entryId = 70
  assert.throws(() => buildCatalog(collision), /无效拾光收藏编号/)
})
