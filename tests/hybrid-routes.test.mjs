import test from 'node:test'
import assert from 'node:assert/strict'
import { hybridRoutes } from '../src/hybrid-routes.ts'
import { items, journalMax, quickCards, search, searchableItems } from '../src/model.ts'
import { flowerRecipeGroups } from '../offline/lib/flower-recipes.ts'

test('路线树按网站顺序展示所有目标花色和完整配对，同色保留两株', () => {
  const routes = hybridRoutes(items)
  assert.equal(routes.length, 24)
  assert.equal(new Set(routes.map(r => r.species)).size, 14)
  assert.deepEqual(routes.slice(0, 2).map(r => r.result.name), ['摇蓝百子莲', '黑绒百子莲'])
  const flowers = new Map(items.filter(i => i.kind === 'flowers').map(i => [i.name, Number(i.id)]))
  const seen = new Set()
  for (const route of routes) {
    assert.equal(route.nodes.length, route.columns * 2 - 1)
    assert.equal(route.joins.length, route.columns - 1)
    assert.ok(route.nodes.every(node => node.icon && node.color && node.column > 0 && node.column < route.columns))
    for (const { left, right, depth } of route.joins) {
      assert.ok(left < right)
      const id = (col, level) => flowers.get(route.nodes.find(n => n.column === col && n.depth === level).name)
      seen.add([id(left, depth), id(right, depth), id((left + right) / 2, depth - 1)].join(','))
    }
  }
  assert.deepEqual(seen, new Set(flowerRecipeGroups.flatMap(g => g.recipes.map(r => r.join(',')))))
  const black = routes.find(r => r.result.name === '黑绒百合')
  assert.equal(black.nodes.filter(n => n.color === '青').length, 4)
  assert.equal(black.nodes.filter(n => n.color === '紫霞').length, 2)
  assert.ok(routes.some(r => r.nodes.some(n => n.name === '紫罗兰' && n.color === '紫')))
})

test('缺少亲本或资料归属错误时跳过整条路线，不把中间产物当作基础花色', () => {
  const routes = hybridRoutes(items.filter(i => i.name !== '青百合'))
  assert.equal(routes.length, 23)
  assert.equal(routes.some(r => r.result.name === '黑绒百合'), false)
  assert.equal(hybridRoutes([]).length, 0)
  assert.equal(hybridRoutes(items.map(i => i.name === '青百合' ? { ...i, name: '青雏菊' } : i)).length, 23)
})

test('矮牵牛三组配方合为一条浅蓝路线，六色图鉴保留花苞检索和来源说明', () => {
  const routes = hybridRoutes(items).filter(r => r.species === '矮牵牛')
  assert.equal(routes.length, 1)
  assert.equal(routes[0].goal, 56050)
  assert.equal(routes[0].label, '白与红可培育出朝颜。白与紫可培育出浅紫。朝颜与浅紫可培育出浅蓝')
  for (const q of ['矮牵牛', '杂交 矮牵牛', '矮牵牛杂交路线']) {
    assert.equal(search(q)[0].key, 'hybrids:矮牵牛')
  }
  const flowers = search('矮牵牛').filter(i => i.kind === 'flowers')
  assert.deepEqual(flowers.map(i => Number(i.id)).sort(), [52072, 52075, 52078, 56048, 56049, 56050])
  assert.ok(flowers.every(i => i.info.some(line => line.includes('待国服实测'))))
  assert.equal(search('浅蓝矮牵牛')[0].key, 'flowers:56050')
  assert.equal(search('红矮牵牛花苞')[0].key, 'flowers:52075')
})

test('基础花名准确命中每种花的一张路线卡，包含完整目标花色且不占用图鉴记录', () => {
  const routes = hybridRoutes(items)
  for (const { species } of flowerRecipeGroups) {
    const hits = quickCards(search(species))
    const cards = hits.filter(item => item.kind === 'hybrids')
    assert.equal(cards.length, 1, species)
    const [card] = cards
    assert.equal(card.id, species)
    assert.equal(card.name, `${species}杂交路线`)
    assert.equal(card.parts, undefined)
    assert.deepEqual(card.info[0].split('、'), routes.filter(r => r.species === species).map(r => r.result.name))
    assert.equal(card.max, 0)
    assert.equal(journalMax(card.key), undefined)
    assert.ok(!items.includes(card) && searchableItems.includes(card))
    assert.equal(search(card.name)[0], card)
    assert.ok(hits.some(item => item.kind === 'flowers'))
    assert.ok(hits.indexOf(card) <= 1)
  }
  assert.equal(search('紫罗兰')[0].kind, 'flowers')
})

test('花种路线支持拼音、首字母和组合搜索，具体花色仍按原条目命中', () => {
  for (const query of ['百合', 'baihe', 'bh', '杂交 百合']) assert.equal(search(query)[0].key, 'hybrids:百合')
  for (const query of ['雏菊', 'chuju', 'cj', '雏菊 路线']) assert.equal(search(query)[0].key, 'hybrids:雏菊')
  for (const query of ['白雏菊', '黑绒百合', '百合盆栽']) {
    const hits = search(query)
    assert.equal(hits[0].name, query)
    assert.ok(!hits.some(item => item.kind === 'hybrids'))
  }
})
