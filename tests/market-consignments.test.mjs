import test from 'node:test'
import assert from 'node:assert/strict'
import { shopPeriod, cropPeriod } from '../offline/functions/period.ts'
import { cachedBoard, parseBoard, saveBoard } from '../src/market-data.ts'
import { indexMarket, search } from '../src/catalog-search.ts'
import { groupOffers } from '../src/catalog-core.ts'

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

  const cache = mockCache(t)
  saveBoard('consignments', board)
  assert.doesNotMatch([...cache.values()].join(''), /模拟发布者|01234567|TESTCODE/)
  const restored = cachedBoard('consignments', lookup, at + 100)
  assert.equal(restored.rows[0].quotePrice, '0')
  assert.equal(restored.rows.length, 200)
  assert.equal(cachedBoard('consignments', lookup, board.expires), undefined)
})

function mockCache(t) {
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  const cache = new Map()
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: key => cache.get(key), setItem: (key, value) => cache.set(key, value), removeItem: key => cache.delete(key),
  } })
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'localStorage', previous)
    else delete globalThis.localStorage
  })
  return cache
}

test('旧版限量寄售缓存即使尚未过期也要重新请求', t => {
  const cache = mockCache(t)
  const board = parse(listing('old', 0))
  cache.set('toolbox.market.v1.consignments', JSON.stringify({
    received: board.received, expires: board.expires, rows: [['123', board.rows[0].key, '单价 0 · ×1']],
  }))
  assert.equal(cachedBoard('consignments', lookup, at + 100), undefined)
  assert.equal(cache.size, 0)
})

for (const count of [6000, 20000]) test(`${count} 条寄售可搜索末条、按商品分页并完整恢复匿名缓存`, t => {
  const cache = mockCache(t)
  const listings = Array.from({ length: count }, (_, i) => ({
    ...listing(`00000000-0000-4000-8000-${String(i).padStart(12, '0')}`, 123, {
      itemId: 100000 + i % 300, stars: 2, shiny: true, size: 12.34, sizeTag: 'max',
      xianyuPrice: 123, xianyuUrl: 'https://m.tb.cn/h.ExampleTest?tk=example',
    }),
    createdAt: at - i, updatedAt: at - i, reports: 0, likes: 0,
  }))
  listings[count - 1] = { ...listing('last', 0, { itemId: 100300 }), profile: { uid: '00011122', starCode: 'LASTCODE' } }
  const payload = { ...current, now, listings }
  const bytes = Buffer.byteLength(JSON.stringify(payload))
  assert.ok(bytes < 16 * 1024 * 1024)
  if (count === 20000) assert.ok(bytes > 8 * 1024 * 1024)
  const board = parseBoard('consignments', payload, (_, id) => ({ name: `商品${id}`, icon: '' }), at, at + 1)
  assert.equal(board.rows.length, count)
  const index = indexMarket(board.rows)
  for (const term of ['商品100300', '00011122', 'lastcode']) {
    assert.deepEqual(search(term, index).map(row => row.quotePrice), ['0'])
  }
  const products = groupOffers(search('寄售', index))
  assert.equal(products.length, 301)
  assert.equal(products.slice(10 * 30)[0].offers[0].uid, '00011122')
  assert.equal(products.reduce((total, product) => total + product.offers.length, 0), count)
  saveBoard('consignments', board)
  const [raw] = cache.values()
  const cachedBytes = Buffer.byteLength(raw, 'utf16le')
  t.diagnostic(`响应 ${bytes} 字节，匿名缓存按 UTF-16 计 ${cachedBytes} 字节`)
  assert.ok(cachedBytes < 4 * 1024 * 1024)
  assert.doesNotMatch(raw, /模拟发布者|01234567|TESTCODE|LASTCODE|m\.tb\.cn/)
  const restored = cachedBoard('consignments', lookup, at + 100)
  assert.equal(restored.rows.length, count)
  assert.equal(restored.rows.at(-1).quotePrice, '0')
  assert.equal(restored.rows.at(-1).key, board.rows.at(-1).key)
  assert.ok(restored.rows.every(row => !row.uid && !row.copy && !row.nick))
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
