import assert from 'node:assert/strict'
import { test } from 'node:test'
import { quickCards, groupOffers, indexMarket, pinsFirst, search } from '../src/model.ts'

test('搜索覆盖全部分类，名称、拼音、材料和星屿特产均可命中', () => {
  assert.ok(search('fanqie').some(x => x.name === '番茄'))
  assert.equal(search('三色锦鲤')[0].name, '三色锦鲤')
  assert.ok(search('小麦').some(x => x.kind === 'crops'))
  assert.ok(search('白雏菊').some(x => x.kind === 'flowers'))
  assert.ok(search('苹果').some(x => x.name === '和煦花果茶'))
  assert.ok(search('特产').some(x => x.kind === 'islands'))
  assert.ok(search('鱼').some(x => x.kind === 'furniture'))
})

test('固定条目只在命中的结果内提到最前，其他项保留相关度顺序', () => {
  const found = search('鱼')
  const target = found.at(-1)
  const ordered = pinsFirst(found, ['unknown:key', target.key])
  assert.deepEqual(ordered, [target, ...found.slice(0, -1)])
  assert.deepEqual(pinsFirst(found, []), found)
})

test('多位玩家按商品合并，玩家号搜索和分类区分准确，换期仍沿用商品图钉', () => {
  const data = ['001', '002', '003'].map((copy, i) => ({ kind: 'market', section: i === 2 ? 'shop' : 'crops', name: '番茄', id: '12', key: `market:${i}`, info: ['价格'], copy }))
  const market = indexMarket(data)
  const hits = groupOffers(search('fq', market).filter(x => x.kind === 'market'))
  assert.equal(hits.length, 2)
  assert.equal(hits[0].offers.length, 2)
  const player = groupOffers(search('菜市 002', market))
  assert.equal(player[0].key, hits[0].key)
  assert.equal(player[0].offers.length, 1)
  assert.equal(player[0].copy, '002')
  assert.ok(search('番茄', market).some(x => x.kind === 'market'))
  assert.ok(search('番茄', market).some(x => x.kind === 'crops'))
})

test('小麦的作物和多渠道行情共用一张卡，市场报价、变异品种保持独立', () => {
  const wheat = search('小麦').find(x => x.name === '小麦')
  const variant = search('小麦').find(x => x.name === '瘦小小麦')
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
