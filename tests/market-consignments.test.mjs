import test from 'node:test'
import assert from 'node:assert/strict'
import { shopPeriod, cropPeriod } from '../offline/functions/period.ts'
import { cachedBoard, parseBoard, saveBoard } from '../src/market-data.ts'

const at = Date.parse('2026-12-18T22:00:00+08:00')
const now = new Date(at).toISOString()
const current = shopPeriod(at)
const lookup = () => undefined
const listing = (id, price, patch = {}) => ({
  id, period: current.period, updatedAt: at, profile: { nick: '模拟发布者', uid: '01234567', starCode: 'TESTCODE' },
  entry: { itemId: 123, priceMin: price, priceMax: price, quantityMin: 1, quantityMax: 1, ...patch },
})
const parse = (...listings) => parseBoard('consignments', { ...current, now, listings }, lookup, at, at + 1)

test('寄售双零单价与正价共存，保留原始数量、排序和匿名缓存', t => {
  const listings = Array.from({ length: 198 }, (_, i) => listing(`zero-${i}`, 0))
  const board = parse(listing('fixed', 96), ...listings, listing('range', 20, { priceMax: 30 }))
  assert.equal(board.rows.length, 200)
  assert.equal(new Set(board.rows.map(row => row.key)).size, 200)
  assert.equal(board.rows.filter(row => row.quotePrice === '0').length, 198)
  assert.equal(board.rows[0].info[0], '单价 0 · ×1')
  assert.deepEqual(board.rows.slice(-2).map(row => row.quotePrice), ['20–30', '96'])

  const previous = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  const cache = new Map()
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: key => cache.get(key), setItem: (key, value) => cache.set(key, value), removeItem: key => cache.delete(key),
  } })
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'localStorage', previous)
    else delete globalThis.localStorage
  })
  saveBoard('consignments', board)
  assert.doesNotMatch([...cache.values()].join(''), /模拟发布者|01234567|TESTCODE/)
  const restored = cachedBoard('consignments', lookup, at + 100)
  assert.equal(restored.rows[0].quotePrice, '0')
  assert.equal(restored.rows.length, 200)
  assert.equal(cachedBoard('consignments', lookup, board.expires), undefined)
})

test('同一寄售记录从正价更新为零时只保留最新报价，不覆盖其他商品', () => {
  const old = { ...listing('same', 25), updatedAt: at - 1 }
  const current = listing('same', 0)
  const other = listing('same', 9, { itemId: 456 })
  for (const board of [parse(old, current, other), parse(current, other, old)]) {
    assert.deepEqual(board.rows.map(row => [row.key, row.quotePrice]), [
      ['market:consignments:123:same', '0'], ['market:consignments:456:same', '9'],
    ])
  }
})

test('寄售异常区间、缺值、跨期和非正数量仍拒绝整批，其他板块不接受零价格', () => {
  const valid = listing('valid', 0)
  for (const [min, max] of [[0, 1], [1, 0], [-1, -1], [2, 1], [0.5, 0.5], ['0', '0'], [null, null], [undefined, undefined], [NaN, NaN]]) {
    assert.throws(() => parse(valid, listing('bad', min, { priceMax: max })), /市场数值异常|市场区间异常/)
  }
  for (const patch of [{ itemId: 0 }, { quantityMin: 0, quantityMax: 0 }, { quantityMin: 0 }, { quantityMax: 0 }]) {
    assert.throws(() => parse(valid, listing('bad', 0, patch)), /市场数值异常/)
  }
  assert.throws(() => parse({ ...valid, updatedAt: 0 }), /市场数值异常/)
  assert.throws(() => parse({ ...valid, period: '2026-12-17' }), /无效市场记录/)
  const crop = cropPeriod(at)
  const posts = [{ ...valid, period: crop.period, entries: [{ cropId: 1, price: 0, updatedAt: at }] }]
  assert.throws(() => parseBoard('crops', { ...crop, now, posts }, lookup, at, at), /市场数值异常/)
})
