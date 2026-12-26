import assert from 'node:assert/strict'
import test from 'node:test'
import { setImmediate as settle } from 'node:timers/promises'
import { createRenderer, ref } from 'vue'
import { useMarket } from '../src/market.ts'
import { startMarket } from '../src/market-refresh.ts'
import { useWindowVisible } from '../src/window-visible.ts'
import { shopPeriod, cropPeriod } from '../offline/functions/period.ts'

function mount(t, load, browse) {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: Date.parse('2026-12-13T12:01:00+08:00') })
  const query = Promise.withResolvers(), calls = [], demand = ref(false)
  let changed, market
  globalThis.document = Object.assign(new EventTarget(), { hidden: false })
  globalThis.window = Object.assign(new EventTarget(), {
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} },
    __TAURI_INTERNALS__: {
      transformCallback(cb) { changed = value => cb({ payload: value }); return 1 },
      async invoke(name, args) {
        if (name === 'toolbox_visible') return query.promise
        if (name === 'read_market') { calls.push(args); throw Error('模拟断网') }
        return 1
      },
    },
  })
  const renderer = createRenderer({ createComment: () => ({}), insert() {}, remove() {} })
  const app = renderer.createApp({ setup() {
    const visible = useWindowVisible(true)
    market = browse ? browse(visible) : useMarket({ minutes: 5 }, demand, visible, load)
    return () => null
  } })
  app.mount({})
  t.after(() => { app.unmount(); delete globalThis.window; delete globalThis.document })
  return { calls, demand, query, market, show: value => changed(value) }
}

const directory = { startMarket, marketItem: () => undefined }

test('旧站全局搜索无结果时仍显示升级提示，手动刷新重取全量并清除提示', async t => {
  const { useBrowse } = await import('../src/components/useBrowse.ts')
  await Promise.all([import('../src/model.ts'), import('../src/market-directory.ts')])
  const s = mount(t, null, visible => useBrowse({ fixed: ref([]), recent: ref([]) }, () => 0,
    { showRecent: false, minutes: 5 }, visible))
  const original = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (name, args) => {
    if (name !== 'read_market') return original(name, args)
    s.calls.push(args)
    const { section, fresh } = args
    const at = Date.now()
    const board = { ...(section === 'crops' ? cropPeriod : shopPeriod)(at), now: new Date(at).toISOString() }
    if (section !== 'consignments') return { ...board, posts: [] }
    if (!fresh) throw { status: 400, unsupportedView: true }
    return { ...board, listings: [{ id: 'last', period: board.period, updatedAt: at, profile: { starCode: 'TESTLAST' },
      entry: { itemId: 123, priceMin: 0, priceMax: 0, quantityMin: 1, quantityMax: 1 } }] }
  }
  s.query.resolve(true)
  s.market.query.value = 'TESTLAST'
  await settle()
  assert.equal(s.market.rows.value.length, 0)
  assert.equal(s.market.marketVisible.value, true)
  assert.match(s.market.status.value, /寄售刷新失败.*网站需更新/)
  t.mock.timers.tick(20000)
  assert.equal(s.calls.length, 3)
  s.market.refresh()
  await settle()
  assert.equal(s.calls.length, 6)
  assert.ok(s.calls.slice(3).every(call => call.fresh))
  assert.doesNotMatch(s.market.status.value, /失败|网站需更新/)
  assert.equal(s.market.rows.value[0].offers[0].quotePrice, '0')
})

test('每日启动不加载市场，隐藏事件优先于迟到查询，恢复后按需刷新，离开市场暂停', async t => {
  let loads = 0
  const s = mount(t, async () => { loads++; return directory })
  await settle()
  s.show(false)
  s.query.resolve(true)
  s.demand.value = true
  await settle()
  assert.equal(loads, 0)
  s.demand.value = false
  s.show(true)
  await settle()
  t.mock.timers.tick(30 * 60000)
  assert.equal(loads, 0)
  s.demand.value = true
  await settle()
  assert.equal(s.calls.length, 3)
  s.show(false)
  await settle()
  t.mock.timers.tick(30 * 60000)
  assert.equal(s.calls.length, 3)
  s.show(true)
  await settle()
  assert.equal(s.calls.length, 6)
  s.demand.value = false
  await settle()
  t.mock.timers.tick(30 * 60000)
  assert.equal(s.calls.length, 6)
  assert.equal(loads, 1)
})

test('设置页首次手动刷新只请求一次，文档隐藏时不请求，恢复不启动定时轮询', async t => {
  const s = mount(t, async () => directory)
  s.query.resolve(true)
  await settle()
  s.market.refresh()
  s.market.refresh()
  await settle()
  assert.equal(s.calls.length, 3)
  assert.ok(s.calls.every(call => call.fresh))
  document.hidden = true
  document.dispatchEvent(new Event('visibilitychange'))
  s.market.refresh()
  document.hidden = false
  document.dispatchEvent(new Event('visibilitychange'))
  await settle()
  t.mock.timers.tick(30 * 60000)
  assert.equal(s.calls.length, 3)
})

test('首次异步加载市场期间收起到托盘，目录返回后不发请求', async t => {
  const pending = Promise.withResolvers()
  const s = mount(t, () => pending.promise)
  s.demand.value = true
  s.query.resolve(true)
  await settle()
  assert.equal(s.market.busy.value, true)
  s.show(false)
  pending.resolve(directory)
  await settle()
  assert.equal(s.market.busy.value, false)
  assert.equal(s.calls.length, 0)
})

test('全局搜索、市场页及市场固定项按需刷新，隐藏的最近记录不触发空搜索刷新', async t => {
  const { useBrowse } = await import('../src/components/useBrowse.ts')
  const fixed = ref([]), recent = ref(['market:crops:7'])
  const s = mount(t, null, visible => useBrowse({ fixed, recent }, () => 0,
    { startup: 'life', showRecent: false, minutes: 5 }, visible))
  const { query, navigate } = s.market
  s.query.resolve(true)
  await settle()
  assert.equal(s.calls.length, 0)
  query.value = '小麦'
  await settle()
  assert.equal(s.calls.length, 3)
  query.value = ''
  await settle()
  t.mock.timers.tick(600000)
  assert.equal(s.calls.length, 3)
  fixed.value = ['market:crops:7']
  await settle()
  assert.equal(s.calls.length, 6)
  navigate('daily')
  await settle()
  t.mock.timers.tick(600000)
  assert.equal(s.calls.length, 6)
  navigate('market')
  await settle()
  assert.equal(s.calls.length, 9)
})


test('Tab 循环主页面，Shift+Tab 在「更多」内循环子页，杂交和星屿页也可全局搜索', async t => {
  const { useBrowse, pages, books } = await import('../src/components/useBrowse.ts')
  const fixed = ref([]), recent = ref([])
  const s = mount(t, null, visible => useBrowse({ fixed, recent }, () => 0, { showRecent: true, minutes: 5 }, visible))
  const b = s.market
  b.cycleBook()
  assert.equal(b.tab.value, 'daily')
  assert.equal(b.book.value, 'creatures')
  for (const page of [...Object.keys(pages).slice(1), 'daily']) {
    b.cyclePage()
    assert.equal(b.tab.value, page)
  }
  b.navigate('atlas')
  assert.equal(pages.atlas, '更多')
  assert.equal(books.other, '其他')
  assert.equal(books.hybrids, '杂交')
  for (const book of [...Object.keys(books).slice(1), 'creatures']) {
    b.cycleBook()
    assert.equal(b.tab.value, 'atlas')
    assert.equal(b.book.value, book)
  }
  b.navigate('atlas', 'hybrids')
  assert.equal(b.hybridView.value, true)
  assert.deepEqual(b.rows.value, [])
  b.query.value = '百子莲'
  assert.equal(b.tab.value, 'quick')
  assert.equal(b.hybridView.value, false)
  b.navigate('atlas', 'islands')
  b.query.value = '鱼'
  assert.equal(b.tab.value, 'quick')
  await import('../src/model.ts')
  await settle()
  const hits = b.rows.value
  assert.ok(hits.length > 3)
  fixed.value = [hits[1].key, hits[2].key]
  recent.value = ['missing:key', hits[3].key, hits[2].key]
  assert.deepEqual(b.rows.value.slice(0, 4).map(x => x.key), [hits[3].key, hits[2].key, hits[1].key, hits[0].key])
  assert.equal(b.rows.value.length, hits.length)
  b.cyclePage()
  assert.equal(b.tab.value, 'daily')
  assert.equal(b.query.value, '')
})

test('已满星只在生物图鉴出现，包含三星与焕彩，切换分类重置', async t => {
  const { useBrowse } = await import('../src/components/useBrowse.ts')
  const { items } = await import('../src/model.ts')
  const keys = items.filter(item => item.kind === 'creatures').slice(0, 5).map(item => item.key)
  const { market: browse } = mount(t, null, visible => useBrowse({ fixed: ref([]), recent: ref([]) },
    item => Math.max(0, keys.indexOf(item.key)), { minutes: 5 }, visible))
  browse.navigate('atlas', 'creatures')
  await settle()
  assert.equal(browse.filters.value.full, '已满星')
  browse.filter.value = 'full'
  assert.deepEqual(browse.rows.value.map(item => item.key), keys.slice(3))
  assert.equal(browse.filters.value.radiant, '焕彩')
  browse.filter.value = 'radiant'
  assert.deepEqual(browse.rows.value.map(item => item.key), [keys[4]])
  browse.navigate('atlas', 'cooking')
  assert.equal(browse.filter.value, 'all')
  assert.equal(browse.filters.value.full, undefined)
  assert.equal(browse.filters.value.radiant, undefined)
})
