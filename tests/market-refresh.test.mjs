import test from 'node:test'
import assert from 'node:assert/strict'
import { setImmediate as settle } from 'node:timers/promises'
import { cropPeriod, shopPeriod } from '../offline/functions/period.ts'
import { startMarket } from '../src/market-refresh.ts'

const noon = Date.parse('2026-12-13T12:00:00+08:00')
const transport = { retryable: true }

function setup(t, now = noon) {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now })
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: undefined })
  const view = { calls: [], errors: {}, empty: false }
  const read = async (section, fresh) => {
    view.calls.push([section, fresh])
    if (view.errors[section]) throw view.errors[section]
    const time = Date.now()
    const period = (section === 'crops' ? cropPeriod : shopPeriod)(time)
    const board = { ...period, now: new Date(time).toISOString() }
    const post = { period: board.period, id: 'offer', profile: {}, updatedAt: time }
    if (section === 'consignments') return { ...board, listings: view.empty ? [] : [{ ...post, entry: {
      itemId: 2, priceMin: 10, priceMax: 10, quantityMin: 1, quantityMax: 1,
    } }] }
    if (section === 'shop') return { ...board, posts: [] }
    return { ...board, posts: [{ ...post, entries: [{ cropId: 7, price: 10, updatedAt: time }] }] }
  }
  view.start = () => {
    const market = startMarket(read, () => undefined, (rows, busy, status) => Object.assign(view, { rows, busy, status }))
    t.after(() => market.stop())
    return market
  }
  view.advance = async ms => { t.mock.timers.tick(ms); await settle() }
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'localStorage', previous)
    else delete globalThis.localStorage
  })
  return view
}

test('寄售首次失败或旧列表为空时不能把菜市报价当作寄售缓存，限流不覆盖失败提示', async t => {
  const view = setup(t)
  view.errors.consignments = Error('坏数据')
  const market = view.start()
  await settle()
  assert.deepEqual(view.rows.map(r => r.section), ['crops'])
  assert.equal(view.status, '寄售刷新失败')
  view.errors = {}
  view.empty = true
  market.refresh()
  await view.advance(5000)
  view.errors = { crops: Error(), consignments: Error(), shop: { status: 429, retryAfter: '900' } }
  market.refresh()
  await settle()
  assert.match(view.status, /^菜市、寄售刷新失败 · 菜市保留当期报价 · 商店限流/)
  await view.advance(20000)
  assert.equal(view.calls.length, 9)
})

test('寄售超限保留上次完整快照，不重试也不误报网站过旧', async t => {
  const view = setup(t)
  const market = view.start()
  await settle()
  const previous = view.rows.find(row => row.section === 'consignments')
  view.errors.consignments = '市场数据过大'
  market.refresh()
  await settle()
  assert.equal(view.status, '寄售刷新失败 · 寄售数据过大 · 保留当期报价')
  assert.equal(view.rows.find(row => row.section === 'consignments'), previous)
  await view.advance(20000)
  assert.equal(view.calls.length, 6)
  view.errors.consignments = { status: 400 }
  market.refresh()
  await settle()
  assert.equal(view.status, '寄售刷新失败 · 保留当期报价')
})

test('仅中断的频道在 20 秒后补发，连续失败不放大，成功后下一次中断可再补发', async t => {
  const view = setup(t)
  const market = view.start()
  await settle()
  view.errors.consignments = transport
  market.refresh()
  await settle()
  assert.equal(view.status, '寄售刷新失败 · 保留当期报价 · 稍后重试')
  market.setMinutes(10)
  await view.advance(19999)
  assert.equal(view.calls.length, 6)
  await view.advance(1)
  assert.deepEqual(view.calls.slice(6), [['consignments', false]])
  assert.equal(view.status, '寄售刷新失败 · 保留当期报价')
  await view.advance(60000)
  assert.equal(view.calls.length, 7)
  view.errors = {}
  market.refresh()
  await settle()
  assert.doesNotMatch(view.status, /失败/)
  await view.advance(5000)
  view.errors.consignments = transport
  market.refresh()
  await settle()
  view.errors = {}
  await view.advance(20000)
  assert.deepEqual(view.calls.slice(13), [['consignments', false]])
  assert.doesNotMatch(view.status, /失败/)
})

test('暂停冻结补发，恢复只补一次，手动接管后仍按五秒去重，429 优先于重试标记', async t => {
  const view = setup(t)
  view.errors = { consignments: transport, shop: { status: 429, retryAfter: '900', retryable: true } }
  const market = view.start()
  await settle()
  market.pause()
  await view.advance(25000)
  assert.equal(view.calls.length, 3)
  view.errors = {}
  market.resume()
  market.resume()
  await settle()
  assert.deepEqual(view.calls.slice(3), [['consignments', false]])
  view.errors.consignments = transport
  market.refresh()
  await settle()
  await view.advance(4999)
  market.refresh()
  assert.equal(view.calls.length, 6)
  await view.advance(1)
  view.errors = {}
  market.refresh()
  await settle()
  await view.advance(20000)
  assert.deepEqual(view.calls.slice(6), [['crops', true], ['consignments', true]])
})

test('寄售换期清除旧报价与旧重试，换期后失败不再承诺保留', async t => {
  const view = setup(t, noon - 6 * 3600000 - 10000)
  const market = view.start()
  await settle()
  view.errors.consignments = transport
  market.refresh()
  await settle()
  assert.match(view.status, /保留当期/)
  view.errors.consignments = Error('格式无效')
  await view.advance(10000)
  assert.equal(view.status, '寄售刷新失败')
  assert.deepEqual(view.rows.map(r => r.section), ['crops'])
  await view.advance(10000)
  assert.equal(view.calls.length, 9)
})
