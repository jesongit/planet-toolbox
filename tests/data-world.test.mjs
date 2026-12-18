import { test } from 'node:test'
import assert from 'node:assert/strict'
import { buildWorld } from '../src/data/world.mjs'

const image = 'a'.repeat(64)
const url = `http://planetimg.localhost/${image}`
function snapshot() {
  return {
    'assets/images.json': { files: { [image]: {} } },
    'items/currencies.json': [], 'items/furniture.json': [], 'items/appearance.json': [],
    'items/design-card-icons.json': [], 'creatures/species.json': [], 'plants/flowers.json': [],
    'items/materials.json': [{ id: 9, name: '果实', image }],
    'plants/crops.json': [{ id: 7, name: '作物种子', image }],
    'plants/variants.json': [{ seedId: 7, fruitId: 9, fruitName: '果实', rankCode: 'normal', formCode: 'normal' }],
    'plants/chains.json': [{ id: 3, name: '灌木种子', image, stages: [{ id: 3 }, { id: 4 }, { id: 5 }] }],
    'plants/gathering.json': [{ id: 4, name: '灌木', image }, { id: 6, name: '灌木' }],
    'characters/neighbors.json': [{ id: 8, name: '友邻' }],
    'world/regions.json': { regions: [{ name: '星域', background: { image, credit: '来源' },
      islands: [{ islandId: 10, unlockVisits: 0, x: 0.5, y: 0.4, image }],
      encounters: [{ islandId: 11, neighborId: 8, restriction: '限制' }] }] },
    'world/islands.json': [{ id: 10, name: '岛', en: 'Island', region: '星域', theme: '灌木', islandType: '植物',
      resources: [{ itemId: 4, name: '灌木', field: 27 }, { itemId: 6, name: '灌木', field: 26 }],
      abundanceChest: { groupId: 1, items: [{ itemId: 9, quantity: 3 }] } }],
    'economy/crop-prices.json': [{ seedId: 7, variants: [{ fruitId: 9 }] }],
    'economy/market.json': [{ id: 19, entity: { domain: 'items/materials', id: 9 }, name: '寄售果实' }],
    'economy/shops.json': { items: [], groups: [{ id: 1, tabId: 5 }, { id: 2, tabId: 1 }],
      offers: [1, 2, 3].map(id => ({ id, itemId: 7, groupId: id === 1 ? 1 : 2 })) },
    'economy/shop-details.json': { offers: [{ id: 3, rawField10: 15 }, { id: 1, rawField10: 5 }, { id: 2, rawField10: 30 }] },
  }
}

test('市场按实体取图、按报价编号排除备忘折扣，并保留作物种子键', () => {
  assert.deepEqual(buildWorld(snapshot()).market, {
    crops: { 7: { name: '果实', icon: url } },
    consignments: { 19: { name: '寄售果实', icon: url } },
    shop: { 7: { name: '作物种子', icon: url, price: 15 } },
  })
})

test('星图保留中间生长阶段与种子关系，未确认的掉落和同名图标不补录', () => {
  const { atlas } = buildWorld(snapshot())
  assert.equal(atlas.maps[0].background, url)
  assert.equal(atlas.maps[0].pins[0].icon, url)
  assert.deepEqual(atlas.maps[0].encounters, [{ id: 11, name: '友邻', note: '限制' }])
  assert.equal(atlas.seedLinks[4].id, 3)
  assert.deepEqual(atlas.icons, { 3: url, 4: url, 6: '', 9: url })
  const groups = atlas.islands[0].groups
  assert.deepEqual(groups.map(g => [g.key, ...g.items.map(i => i.id)]), [['plants', 4], ['other', 6], ['abundanceChest', 9]])
  assert.equal(groups[2].items[0].quantity, 3)
})

test('缺失报价关联或图片索引时拒绝生成资料', () => {
  const files = snapshot()
  files['economy/shop-details.json'].offers.pop()
  assert.throws(() => buildWorld(files), /缺少商店报价关联/)
  const broken = snapshot()
  broken['assets/images.json'].files = {}
  assert.throws(() => buildWorld(broken), /无效的资源图片/)
})
