import assert from 'node:assert/strict'
import { test } from 'node:test'
import { quickCards, groupOffers, indexMarket, pinsFirst, search } from '../src/model.ts'

test('搜索范围独立于浏览菜单，生物包含作物与花卉', () => {
  assert.deepEqual(new Set(search('', 'life').map(x => x.kind)), new Set(['creatures', 'crops', 'flowers', 'other']))
  assert.ok(search('', 'life').filter(x => x.kind === 'other').every(x => x.section === 'plants'))
  assert.ok(search('fanqie', 'life').some(x => x.name === '番茄'))
  assert.equal(search('三色锦鲤', 'life')[0].name, '三色锦鲤')
  assert.ok(search('小麦', 'life').some(x => x.kind === 'crops'))
  assert.ok(search('白雏菊', 'life').some(x => x.kind === 'flowers'))
  assert.ok(search('苹果', 'cooking').some(x => x.name === '和煦花果茶'))
  assert.equal(search('和煦花果茶', 'furniture').length, 0)
})

test('固定条目只在命中的结果内提到最前，其他项保留相关度顺序', () => {
  const found = search('鱼', 'life')
  const target = found.at(-1)
  const ordered = pinsFirst(found, ['cooking:2110024', target.key])
  assert.deepEqual(ordered, [target, ...found.slice(0, -1)])
  assert.deepEqual(pinsFirst(found, []), found)
})

test('多位玩家按商品合并，玩家号搜索和分类区分准确，换期仍沿用商品图钉', () => {
  const data = ['001', '002', '003'].map((copy, i) => ({ kind: 'market', section: i === 2 ? 'shop' : 'crops', name: '番茄', id: '12', key: `market:${i}`, info: ['价格'], copy }))
  const market = indexMarket(data)
  const hits = groupOffers(search('fq', 'market', market))
  assert.equal(hits.length, 2)
  assert.equal(hits[0].offers.length, 2)
  const player = groupOffers(search('菜市 002', 'market', market))
  assert.equal(player[0].key, hits[0].key)
  assert.equal(player[0].offers.length, 1)
  assert.equal(player[0].copy, '002')
  assert.ok(search('番茄', 'all', market).some(x => x.kind === 'market'))
  assert.ok(!search('番茄', 'life', market).some(x => x.kind === 'market'))
})

test('小麦的作物和多渠道行情共用一张卡，市场报价、变异品种保持独立', () => {
  const wheat = search('小麦', 'life').find(x => x.name === '小麦')
  const variant = search('小麦', 'life').find(x => x.name === '瘦小小麦')
  const offers = groupOffers(['crops','crops','consignments','shop'].map((section, i) => ({
    name: '小麦', section, id: section === 'crops' ? '30212' : '30215', key: `offer${i}`, kind: 'market', info: ['报价'], copy: `CODE${i}`,
  })))
  const rows = pinsFirst([variant, wheat, ...offers], [offers[0].key])
  const merged = quickCards(rows)
  assert.equal(merged.length, 2)
  assert.equal(merged[0].key, wheat.key)
  assert.deepEqual(merged[0].parts.map(x => x.section ?? x.kind), ['crops', 'crops', 'consignments', 'shop'])
  assert.equal(merged[0].parts[1].offers.length, 2)
  assert.equal(merged[0].parts[2].offers[0].copy, 'CODE2')
  assert.equal(merged[1], variant)
  assert.equal(quickCards(offers).length, 1)
  assert.equal(wheat.parts, undefined)
})
