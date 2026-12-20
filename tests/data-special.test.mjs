import assert from 'node:assert/strict'
import test from 'node:test'
import { buildSpecial } from '../src/data/special.mjs'

function fixture() {
  return {
    'items/materials.json': [
      { id: 1, name: '果子', obtain: '采集' }, { id: 2, name: '奶', obtain: '格连商店购买' },
      { id: 3, name: '花瓣' }, { id: 4, name: '未确认食材' },
    ],
    'items/appearance.json': [{ id: 9, name: '衣服' }],
    'items/furniture.json': [{ id: 2235, name: '木桩' }],
    'creatures/species.json': [], 'plants/gathering.json': [],
    'plants/chains.json': [{ id: 8, name: '树种' }], 'plants/flowers.json': [{ materialId: 3 }],
    'characters/neighbors.json': [
      { id: 11, name: '甲', avatarImage: 'a'.repeat(64), birthday: { month: 7, day: 1 },
        preferences: { like: [2235, 1100009, 8, 7], dislike: [1] } },
      { id: 999, name: '乙', birthday: {}, preferences: { like: [], dislike: [] } },
    ],
    'economy/shops.json': { offers: [{ id: 9, itemId: 2 }] },
    'economy/shop-details.json': { offers: [{ id: 9, rawField10: 10 }] },
    'cooking/prices.json': { proficiencyBonuses: [0, 1000], ingredients: [{ itemId: 1, price: 6 }, { itemId: 2, price: 2 }] },
    'cooking/ingredients.json': [{ condition: '果或花', itemIds: [3, 1, 4] }],
    'cooking/recipes.json': [{
      id: 6, name: '果奶', productId: 7, image: 'b'.repeat(64), type: 'NORMAL', appliance: '煮锅', stamina: 20,
      ingredients: [{ slot: 1, condition: '果或花', quantity: 2, label: '水果 / 花', tier: 'gold' },
        { slot: 2, itemId: 2, quantity: 1, label: '奶' }],
      defaultSlots: [{ slot: 2, itemId: 2 }, { slot: 1, itemId: 1 }],
      exactIngredients: [{ itemId: 1, quantity: 2 }, { itemId: 2, quantity: 1 }],
    }],
  }
}

test('菜谱按槽号分配推荐，保持候选顺序并区分商店支出与回收价', () => {
  const { cooking: [recipe], rules, cookingBonuses } = buildSpecial(fixture())
  assert.equal(recipe.key, 'cooking:6')
  assert.equal(recipe.icon, `http://planetimg.localhost/${'b'.repeat(64)}`)
  assert.equal(recipe.extra, '果子 ×2；奶 ×1')
  assert.equal(recipe.stamina, 20)
  assert.equal(recipe.max, 4)
  assert.deepEqual(recipe.slots.map(x => x.recommendedId), [1, 2])
  assert.equal(recipe.slots[0].label, '金色 · 水果 / 花 ×2')
  assert.deepEqual(rules['果或花'].map(x => [x.itemId, x.candidate]), [[3, false], [1, false], [4, true]])
  assert.equal(rules['id:2'][0].price, 10)
  assert.equal(rules['id:2'][0].buyback, 2)
  assert.deepEqual(cookingBonuses, [0, 1000])
})

test('礼物使用产物 ID、种子 ID，并保留服饰偏好，生日缺失时不拼接空值', () => {
  const { neighbors: [first, second] } = buildSpecial(fixture())
  assert.deepEqual(first.friend.like, [{ id: 2235, name: '木桩', affinity: 4 }, { id: 1100009, name: '衣服' }, { id: 8, name: '树种' }, { id: 7, name: '果奶' }])
  assert.deepEqual(first.friend.dislike, [{ id: 1, name: '果子' }])
  assert.equal(first.friend.birthday, '7月1日')
  assert.ok(first.friend.likeTags.length)
  assert.equal(second.friend.birthday, '')
  assert.deepEqual(second.info, ['暂无具名喜好'])
  assert.equal(second.icon, '')
})

test('显式远端好感值和空标签优先，冲突商店报价不用于成本估计', () => {
  const files = fixture()
  files['characters/neighbors.json'][0].preferences = { like: [{ id: 2235, affinity: 3 }], dislike: [], likeTags: [] }
  files['economy/shops.json'].offers.push({ id: 10, itemId: 2 })
  files['economy/shop-details.json'].offers.push({ id: 10, rawField10: 20 })
  const { neighbors: [first], rules } = buildSpecial(files)
  assert.equal(first.friend.like[0].affinity, 3)
  assert.deepEqual(first.friend.likeTags, [])
  assert.equal(rules['id:2'][0].price, undefined)
})
