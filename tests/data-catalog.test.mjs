import assert from 'node:assert/strict'
import test from 'node:test'
import { buildCatalog } from '../src/data/catalog.mjs'
import { hybridRoutes } from '../src/hybrid-routes.ts'
import { qualityName, validQualityRank } from '../src/data/quality.ts'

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
  assert.match(items.rows.at(-1).words, /蓝色/)
  assert.doesNotMatch(items.rows.at(-1).extra, /蓝色/)
})

test('生物卡片显示限定地区，保留星屿特产和搜索原文，空地区不从栖息地推断', () => {
  const files = fixture()
  const conditions = { habitat: '内陆河流', method: '钓鱼；河域钓取', season: '全年', region: '禾夏H83区星屿特产', time: '全天', weather: '任意天气' }
  Object.assign(files['creatures/species.json'][0], { name: '三色锦鲤', category: '河鱼', ...conditions })
  files['items/furniture.json'][0].region = '塔法'
  const { items, recognition } = buildCatalog(files)
  const [other, koi] = items.rows
  assert.deepEqual(koi.creature, { region: '禾夏H83区', source: '钓鱼 · 内陆河流 · 星屿特产', limits: '' })
  assert.deepEqual(other.creature, { region: undefined, source: '', limits: '' })
  assert.equal(koi.extra, '钓鱼；河域钓取 · 全年')
  assert.deepEqual(koi.info, ['内陆河流 · 全天 · 任意天气', koi.extra, '河鱼 · 禾夏H83区星屿特产'])
  assert.deepEqual(recognition.slice(0, 2), [['creatures:2', '大鱼'], ['creatures:1', '三色锦鲤']])
  assert.ok(items.rows.filter(x => x.kind !== 'creatures').every(x => !('creature' in x)))
  files['creatures/species.json'][0].region = '  '
  assert.equal(buildCatalog(files).items.rows[1].creature.region, undefined)
})

test('植物展示果实和花材名，本机使用植株 ID，分享用正式收录 ID', () => {
  const { items, recognition, journal } = buildCatalog(fixture())
  assert.deepEqual(recognition.slice(-4, -2), [['crops:7', '小麦'], ['flowers:8', '小花']])
  assert.deepEqual(journal.codexAliases, { 70: 'crops:7', 80: 'flowers:8', 9: 'other:9', 10: 'other:10' })
  assert.deepEqual(journal.limits.other, { 9: 1, 10: 1 })
  assert.equal(items.rows.find(x => x.key === 'flowers:8').icon, `http://planetimg.localhost/${'f'.repeat(64)}`)
})

test('已缓存的六色矮牵牛仅凭花株和图鉴记录即可恢复路线和配对提示，沿用原花材编号', () => {
  const files = fixture()
  for (const [id, materialId, color] of [
    [52072, 52073, '白'], [52075, 52076, '红'], [52078, 52079, '紫'],
    [56048, 56248, '浅紫'], [56049, 56249, '朝颜'], [56050, 56250, '浅蓝'],
  ]) {
    const materialName = color + '矮牵牛'
    files['plants/flowers.json'].push({ id, materialId, materialName, name: materialName + '株' })
    files['collection/official.json'].push({ category: 'flowers', entityId: id, entryId: materialId })
    files['collection/entries.json'].push({ category: 'flowers', id: materialId })
  }
  const { items, journal } = buildCatalog(files)
  const routes = hybridRoutes(items.rows)
  assert.deepEqual(routes.map(r => r.goal), [56050])
  assert.equal(journal.codexAliases[56250], 'flowers:56050')
  const flower = id => items.rows.find(x => x.key === `flowers:${id}`)
  assert.match(flower(56048).extra, /白矮牵牛 × 紫矮牵牛/)
  assert.ok(flower(52072).info.some(line => line.includes('紫矮牵牛 → 浅紫矮牵牛')))
  assert.match(flower(52078).extra, /白矮牵牛 → 浅紫矮牵牛/)
  const blue = flower(56050)
  assert.match(blue.extra, /朝颜矮牵牛 × 浅紫矮牵牛/)
  assert.ok(blue.info.some(line => line.includes('待国服实测')))
})

test('基础品质按物种、果实和花材编号取值，不改变手账、搜索及识别顺序', () => {
  const files = fixture()
  const before = buildCatalog(files)
  files['economy/market.json'].push(
    { kind: 'creature', id: 1, shiny: true, qualityRank: 0 },
    { kind: 'item', id: 1, qualityRank: 3 },
    { kind: 'item', id: 2, qualityRank: 3 },
    { kind: 'item', id: 7, qualityRank: 0 },
    { kind: 'item', id: 70, qualityRank: 2 },
    { kind: 'item', id: 80, qualityRank: 3 },
    { kind: 'creature', id: 10, qualityRank: 2 },
  )
  const { items, journal, recognition } = buildCatalog(files)
  const ranks = new Map(items.rows.map(row => [row.key, row.qualityRank]))
  assert.equal(ranks.get('creatures:1'), 0)
  assert.equal(ranks.get('creatures:2'), undefined)
  assert.equal(ranks.get('crops:7'), 2)
  assert.equal(ranks.get('flowers:8'), 3)
  assert.equal(ranks.get('other:10'), 1)
  assert.deepEqual(journal, before.journal)
  assert.deepEqual(recognition, before.recognition)
  const withoutQuality = ({ qualityRank, ...rest }) => rest
  assert.deepEqual(items.rows.map(withoutQuality), before.items.rows.map(withoutQuality))
})

test('优先使用原始品质，保留白色与焕彩，未知值不猜测', () => {
  const files = fixture()
  files['items/furniture.json'][0].qualityRank = 4
  files['items/furniture.json'][1].qualityRank = 5
  files['items/appearance.json'].push({ id: 20, name: '短袖', category: '服装', qualityRank: 2 })
  files['cooking/recipes.json'].push({ id: 21, name: '花茶', qualityRank: 1, ingredients: [], exactIngredients: [] })
  files['plants/flowers.json'][0].qualityRank = 0
  files['economy/market.json'].push({ kind: 'item', id: 80, qualityRank: 3 })
  const { items } = buildCatalog(files)
  const ranks = new Map(items.rows.map(row => [row.key, row.qualityRank]))
  assert.equal(ranks.get('furniture:3'), 4)
  assert.equal(ranks.get('furniture:4'), undefined)
  assert.equal(ranks.get('appearance:20'), 2)
  assert.equal(ranks.get('cooking:21'), 1)
  assert.equal(ranks.get('flowers:8'), 0)
  assert.deepEqual([0, 1, 2, 3, 4].map(qualityName), ['白色', '蓝色', '紫色', '金色', '焕彩'])
  for (const value of [undefined, null, false, '0', -1, 2.5, 5, NaN]) {
    assert.equal(validQualityRank(value), undefined)
    assert.equal(qualityName(value), undefined)
  }
})

test('同名家具核对正式收录、英文名和图片，候选冲突时不合并', () => {
  const files = fixture()
  const { journal } = buildCatalog(files)
  assert.deepEqual(journal.furnitureAliases, { 'furniture:4': 'furniture:3' })
  assert.deepEqual(journal.categoryAliases, ['furniture:4'])
  assert.deepEqual(journal.limits.furniture, { 3: 1, 4: 0, 5: 1 })
  const rows = buildCatalog(files).items.rows
  assert.equal(rows.find(x=>x.key==='furniture:5').outsideCodex,true)
  assert.ok(!rows.find(x=>x.key==='furniture:3').outsideCodex)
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
