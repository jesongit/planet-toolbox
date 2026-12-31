import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { parse, compileScript } from 'vue/compiler-sfc'
import ts from 'typescript'
import { reactive, Comment } from 'vue'
import { setImmediate as settle } from 'node:timers/promises'
import { cropPeriod, shopPeriod } from '../offline/functions/period.ts'
import { cachedBoard, parseBoard, saveBoard, sections } from '../src/market-data.ts'
import { startMarket } from '../src/market-refresh.ts'

const noon = Date.parse('2026-12-13T12:00:00+08:00')
const lookup = (_, id) => ({ name: `商品${id}`, icon: '/local.webp', price: 88 })
function data(section, time = Date.now()) {
  const current = section === 'crops' ? cropPeriod(time) : shopPeriod(time)
  const board = { ...current, now: new Date(time).toISOString() }
  const post = { period: board.period, id: 'post1', updatedAt: time,
    profile: { nick: '测试昵称', uid: '00046789', starCode: 'CODE_A' } }
  if (section === 'consignments') return { ...board, listings: [{ ...post, entry: {
    itemId: 5, priceMin: 10, priceMax: 12, quantityMin: 2, quantityMax: 2, stars: 2, shiny: true, sizeTag: 'min', size: 4,
  } }] }
  if (section === 'shop') return { ...board, posts: [{ ...post, items: [{ itemId: 6, updatedAt: time, inside: true }] }] }
  return { ...board, posts: [{ ...post, entries: [{ cropId: 7, price: 12, updatedAt: time }] }] }
}
function setup(t, at = noon) {
  t.mock.timers.enable({ apis: ['Date', 'setTimeout'], now: at })
  const cache = new Map()
  const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: k => cache.get(k), setItem: (k, v) => cache.set(k, v), removeItem: k => cache.delete(k),
  } })
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'localStorage', original)
    else delete globalThis.localStorage
  })
  const view = { calls: [], cache, read: section => data(section) }
  view.start = () => {
    const controller = startMarket(async (section, fresh) => {
      view.calls.push([section, fresh])
      return view.read(section)
    }, lookup, (rows, busy, status) => Object.assign(view, { rows, busy, status }))
    t.after(() => controller.stop())
    return controller
  }
  return view
}

test('只允许三个固定公开 GET，寄售始终读取全量，手动刷新带 fresh，不跟随重定向，读写都带版本', () => {
  const rust = readFileSync(new URL('../src-tauri/src/market.rs', import.meta.url), 'utf8')
  const publish = readFileSync(new URL('../src-tauri/src/shop_publish.rs', import.meta.url), 'utf8')
  assert.match(rust, /concat!\("planet-toolbox\/", env!\("CARGO_PKG_VERSION"\)\)/)
  assert.match(rust, /\.user_agent\(MARKET_AGENT\)/)
  assert.match(rust, /market_client\(\)\?\s*\.get\(url\)/)
  assert.match(publish, /crate::market::market_client\(\)\?\s*\.post\(/)
  assert.doesNotMatch(publish, /Client::builder/)
  assert.match(publish, /\.timeout\(Duration::from_secs\(10\)\)/)
  assert.match(rust, /RETRY_AFTER/)
  const base = 'https://xbgd.pid.im/api/market/'
  assert.deepEqual(rust.match(/https?:[^"\s]+/g), [
    'crops?fresh=1', 'crops', 'consignments?view=all&fresh=1', 'consignments?view=all', 'shop?fresh=1', 'shop',
  ].map(s => base + s))
  assert.match(rust, /\.redirect\(Policy::none\(\)\)/)
  assert.match(rust, /\.get\(url\)/)
  assert.doesNotMatch(rust, /\.(post|put|patch|delete|request|header|bearer_auth|basic_auth|cookie_store)\(/)
})

test('按商品和帖子去重，菜价从高到低，星空码独立解析，未知图标不使用接口值', () => {
  const board = data('crops', noon)
  const post = board.posts[0]
  post.entries.push({ cropId: 7, price: 2, updatedAt: noon - 1 })
  board.posts.push({ ...post, id: 'post2', profile: { starCode: 'AB-3' }, entries: [{ cropId: 7, price: 25, updatedAt: noon }] })
  board.icon = 'https://example.invalid/x'
  const parse = () => parseBoard('crops', board, () => undefined, noon, noon).rows
  const rows = parse()
  assert.deepEqual(rows.map(r => r.info[0]), ['菜价 25', '菜价 12'])
  assert.deepEqual(rows.map(r => r.copy), ['AB-3', 'CODE_A'])
  assert.ok(rows.every(r => r.icon === '' && r.key.startsWith('market:crops:') && r.max === 0 && r.id === '7'))
  assert.deepEqual(parse().map(r => r.key), rows.map(r => r.key))
  board.period = '2026-12-13-0'
  assert.throws(parse)
})

test('首轮三个请求，手动刷新去重，缓存立即展示且不持久化玩家资料', async t => {
  const view = setup(t)
  const market = view.start()
  market.refresh()
  market.resume()
  await settle()
  assert.deepEqual(view.calls, sections.map(s => [s, false]))
  assert.deepEqual(view.rows.map(r => r.section), sections)
  assert.match(view.rows[1].info[0], /10–12 · ×2 · 2星 · 焕彩 · MIN/)
  assert.match(view.rows[2].info[0], /店内 · 参考价 88 碎钱/)
  assert.doesNotMatch([...view.cache.values()].join(''), /测试昵称|00046789|CODE_A/)
  market.refresh()
  market.refresh()
  await settle()
  assert.deepEqual(view.calls.slice(3), sections.map(s => [s, true]))
  market.stop()
  view.read = () => { throw Error() }
  view.start()
  assert.equal(view.busy, false)
  assert.equal(view.calls.length, 6)
  assert.equal(view.rows.length, 3)
  assert.ok(view.rows.every(r => !r.copy && !r.extra && !r.nick && !r.uid))
  assert.deepEqual(view.rows.map(r => r.quotePrice), ['12', '10–12', '88'])
  t.mock.timers.tick(300000)
  await settle()
  assert.deepEqual(view.calls.slice(6), [['crops', false], ['consignments', false]])
  assert.match(view.status, /失败.*保留当期/)
  assert.equal(view.busy, false)
})

for (const hour of [6, 12, 20]) test(`北京时间 ${hour} 点按服务端时钟换期，刷新失败也清理过期条目`, async t => {
  const boundary = noon + (hour - 12) * 3600000
  const view = setup(t, boundary - 1000 + 90000)
  view.read = s => data(s, Date.now() - 90000)
  view.start()
  await settle()
  view.read = () => ({})
  t.mock.timers.tick(1000)
  await settle()
  const expired = hour === 6 ? sections : ['crops']
  assert.deepEqual(view.calls.slice(3).map(([s]) => s), expired)
  assert.equal(view.rows.length, 3 - expired.length)
  assert.equal(view.cache.size, view.rows.length)
  assert.match(view.status, /失败/)
})

test('即使首轮未返回或刷新间隔为 15 分钟也立即换期，忽略迟到响应', async t => {
  const view = setup(t, noon - 1000)
  const delayed = Promise.withResolvers()
  view.read = s => s === 'crops' ? delayed.promise : data(s)
  const controller = view.start()
  controller.setMinutes(15)
  await settle()
  view.read = s => data(s)
  t.mock.timers.tick(1000)
  await settle()
  assert.deepEqual(view.calls.slice(3), [['crops', true]])
  assert.equal(view.rows.length, 3)
  const rows = view.rows
  delayed.resolve(data('crops', noon - 500))
  await settle()
  controller.resume()
  assert.equal(view.rows, rows)
  assert.equal(view.calls.length, 4)
})

test('定时刷新独立降级，超时忽略迟到响应，卸载后不再更新', async t => {
  const view = setup(t)
  const market = view.start()
  market.setMinutes(10)
  await settle()
  const delayed = Promise.withResolvers()
  view.read = s => s === 'shop' ? delayed.promise : s === 'crops' ? { ...data(s), posts: [] } : null
  t.mock.timers.tick(600000)
  await settle()
  assert.equal(view.calls.length, 6)
  assert.equal(view.busy, true)
  assert.deepEqual(view.rows.map(r => r.section), ['consignments', 'shop'])
  t.mock.timers.tick(18000)
  await settle()
  assert.equal(view.busy, false)
  assert.match(view.status, /寄售、商店刷新失败/)
  delayed.resolve({ ...data('shop'), posts: [] })
  await settle()
  assert.equal(view.rows.length, 2)
  view.read = s => data(s)
  market.refresh()
  market.stop()
  t.mock.timers.tick(600000)
  await settle()
  assert.equal(view.rows.length, 2)
  assert.equal(view.calls.length, 9)
})

test('手动刷新完成后五秒内重复点击不重发', async t => {
  const view = setup(t)
  const market = view.start()
  await settle()
  market.refresh()
  await settle()
  t.mock.timers.tick(4999)
  market.refresh()
  await settle()
  assert.equal(view.calls.length, 6)
  t.mock.timers.tick(1)
  market.refresh()
  await settle()
  assert.equal(view.calls.length, 9)
})

test('429 按频道遵守 Retry-After 秒数和日期，不被切换设置、换期或手动刷新绕过', async t => {
  const view = setup(t, noon - 1000)
  view.read = s => {
    if (s === 'shop') return data(s)
    throw { status: 429, retryAfter: s === 'crops' ? '900' : new Date(Date.now() + 1200000).toUTCString() }
  }
  const market = view.start()
  await settle()
  assert.match(view.status, /菜市、寄售限流/)
  t.mock.timers.tick(1000)
  market.setMinutes(10)
  market.setMinutes(5)
  market.refresh()
  await settle()
  assert.deepEqual(view.calls.slice(3), [['shop', true]])
  view.read = s => data(s)
  t.mock.timers.tick(899000)
  await settle()
  assert.deepEqual(view.calls.slice(4), [['crops', true], ['shop', false]])
  t.mock.timers.tick(300000)
  await settle()
  assert.deepEqual(view.calls.slice(6), [['crops', false], ['consignments', false]])
  assert.doesNotMatch(view.status, /限流/)
})

test('连续 429 指数退避，成功后恢复原来的间隔', async t => {
  const view = setup(t)
  view.read = s => { if (s === 'crops') throw { status: 429 }; return data(s) }
  view.start()
  await settle()
  const crops = () => view.calls.filter(([s]) => s === 'crops').length
  for (const expected of [2, 2, 3, 4]) {
    t.mock.timers.tick(300000)
    await settle()
    assert.equal(crops(), expected)
    if (expected === 2) view.read = s => data(s)
  }
})

test('三个市场星空码独立解析，缺失时不使用 UID', () => {
  for (const section of sections) {
    const board = data(section, noon)
    const profile = (board.posts ?? board.listings)[0].profile
    const first = () => parseBoard(section, board, lookup, noon, noon).rows[0]
    profile.starCode = '00123'
    assert.equal(first().copy, '00123')
    assert.equal(first().nick, '测试昵称')
    assert.equal(first().extra, '测试昵称 · 00046789 · 00123 · 12:00')
    profile.starCode = ''
    assert.equal(first().copy, undefined)
    assert.equal(first().extra, '测试昵称 · 00046789 · 12:00')
  }
})

test('市场商品小图标在共用的图鉴外框内垂直居中', () => {
  const css = readFileSync(new URL('../src/style.css', import.meta.url), 'utf8')
  const rule = css.match(/\.market-line\s+\.item-icon\s*\{([^}]*)\}/)?.[1]
  assert.match(rule, /align-self:\s*center\b/)
})

// 在内存里运行实际组件，直接触发 Vue 节点上的点击处理器。
function renderOffers(section, label, busy = false) {
  const source = readFileSync(new URL('../src/components/Offers.vue', import.meta.url), 'utf8')
  const { descriptor } = parse(source, { filename: 'Offers.vue' })
  const { content } = compileScript(descriptor, { id: 'offers', inlineTemplate: true })
  const exports = {}
  const code = ts.transpile(content, { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 })
  new Function('require', 'exports', code)(createRequire(new URL('../src/components/Offers.vue', import.meta.url)), exports)
  const first = parseBoard(section, data(section, noon), lookup, noon, noon).rows[0]
  const second = { ...first, key: 'second', nick: '另一位', uid: '00000001', quotePrice: '9', copy: 'CODE_B' }
  const item = reactive({ name: '测试商品', section, offers: [first, second] })
  const events = []
  const emit = (...args) => events.push(args)
  const render = exports.default.setup({ item, label, busy }, { expose() {}, emit })
  function nodes(vnode) {
    return [vnode, ...Array.isArray(vnode.children) ? vnode.children.flatMap(nodes) : []]
  }
  const tree = () => nodes(render({ item, label, busy, $emit: emit }, []))
  const buttons = () => tree().filter(node => node.type === 'button').map(node => node.props)
  const text = () => tree().filter(node => node.type !== Comment).map(node => typeof node.children === 'string' ? node.children : '').join('')
  return { item, events, buttons, text, tree }
}

test('报价长名称只省略前段末尾，保留区分礼盒的后缀和完整悬停名称', () => {
  const { item, tree, text } = renderOffers('shop', '商店')
  for (const suffix of ['·一', '·二', '·三']) {
    item.name = '禾夏创想礼盒' + suffix
    const nodes = tree()
    assert.equal(nodes.find(n => n.type === 'strong').props.title, item.name)
    assert.equal(nodes.find(n => n.props?.class === 'name-start').children, '禾夏创想礼盒')
    assert.ok(nodes.some(n => n.type === 'span' && n.children === suffix))
    assert.ok(text().startsWith(item.name + '商店'))
  }
  item.name = '小麦'
  assert.equal(tree().some(n => n.props?.class === 'name-start'), false)
  assert.ok(text().startsWith('小麦商店'))
})

test('报价仅对有效星空码提示拜访，处理期间禁用两个号码按钮', () => {
  const { item, events, buttons } = renderOffers('shop', '商店')
  assert.doesNotMatch(buttons()[0].title, /拜访/)
  item.offers[0].copy = 'ab01CD23'
  assert.match(buttons()[0].title, /复制.*拜访/)
  assert.match(buttons()[0]['aria-label'], /拜访/)
  assert.doesNotMatch(buttons()[1].title, /拜访/)
  buttons()[0].onClick()
  assert.deepEqual(events, [['copy', { label: '星空码', value: 'ab01CD23' }]])
  assert.deepEqual(renderOffers('shop', '商店', true).buttons().map(b => b.disabled), [true, true, false])
})

for (const [section, label, price] of [['crops', '菜市', '12'], ['consignments', '寄售', '10–12'], ['shop', '商店', '88']]) {
  test(`${label}市场名称后紧跟价格，星空码与 UID 分别复制`, () => {
    const { text, item, buttons, events } = renderOffers(section)
    const start = `测试商品${price}`
    assert.equal(text(), `${start}CODE_A00046789`)
    assert.equal(buttons().length, 3)
    assert.equal(buttons()[0]['aria-label'], '星空码 CODE_A')
    assert.equal(buttons()[1]['aria-label'], 'UID 00046789')
    buttons()[0].onClick()
    buttons()[1].onClick()
    item.offers[0].uid = undefined
    assert.equal(text(), `${start}CODE_A—`)
    assert.equal(buttons()[0].disabled, false)
    assert.equal(buttons()[1].disabled, true)
    buttons()[1].onClick()
    assert.deepEqual(events, [['copy', { label: '星空码', value: 'CODE_A' }], ['copy', { label: 'UID', value: '00046789' }]])
  })
  test(`${label}速查切换报价同步更新两个标签，缺少星空码仍可复制 UID`, () => {
    const { item, events, buttons, text } = renderOffers(section, label)
    assert.equal(text(), `测试商品${label}${price}CODE_A00046789`)
    assert.equal(buttons()[2]['aria-label'], '换一条')
    buttons()[2].onClick()
    assert.equal(text(), `测试商品${label}9CODE_B00000001`)
    buttons()[0].onClick()
    buttons()[1].onClick()
    item.offers.pop()
    item.offers[0].copy = undefined
    assert.deepEqual(buttons().map(button => button.disabled), [true, false, true])
    buttons()[0].onClick()
    buttons()[1].onClick()
    assert.deepEqual(events, [['copy', { label: '星空码', value: 'CODE_B' }], ['copy', { label: 'UID', value: '00000001' }], ['copy', { label: 'UID', value: '00046789' }]])
  })
}

test('单来源与合并搜索卡各报价行均含商品名和渠道，切换报价互不干扰', async () => {
  const { quickCards, groupOffers } = await import('../src/model.ts')
  const rows = ['crops', 'shop'].flatMap(section => {
    const [row] = parseBoard(section, data(section, noon), lookup, noon, noon).rows
    return [{ ...row, name: '小麦' }, { ...row, key: `${row.key}:2`, name: '小麦', copy: 'CODE_B', quotePrice: '9' }]
  })
  const offers = groupOffers(rows)
  const [single] = quickCards([offers[0]])
  const [merged] = quickCards([...offers, { key: 'crops:1', kind: 'crops', name: '小麦' }])
  assert.equal(single.parts, undefined)
  assert.equal(merged.parts[0].kind, 'crops')
  const render = item => {
    const component = renderOffers(item.section, item.section === 'shop' ? '商店' : '菜市')
    Object.assign(component.item, item)
    return component
  }
  const [crop, shop] = merged.parts.slice(1).map(render)
  assert.equal(render(single).text(), '小麦菜市12CODE_A00046789')
  assert.equal(crop.text(), render(single).text())
  crop.buttons()[2].onClick()
  assert.equal(crop.text(), '小麦菜市9CODE_B00046789')
  assert.equal(shop.text(), '小麦商店88CODE_A00046789')
})

test('商店只展示参考价，实时与缓存报价均不在文字或悬停中显示位置', t => {
  const { cache } = setup(t)
  const { item, text, tree, buttons } = renderOffers('shop', '商店')
  for (const inside of [true, false]) {
    const board = data('shop', noon)
    board.posts[0].items[0].inside = inside
    const snapshot = parseBoard('shop', board, lookup, noon, noon)
    saveBoard('shop', snapshot)
    const saved = [...cache.values()][0]
    assert.match(saved, inside ? /店内/ : /店外/)
    const cached = cachedBoard('shop', lookup, noon)
    for (const source of [snapshot, cached]) {
      item.offers = source.rows
      assert.equal(text(), source === cached ? '测试商品商店88仅缓存—' : '测试商品商店88CODE_A00046789')
      assert.equal(tree().find(node => node.type === 'b').props.title, '参考价 88')
      assert.equal(tree().find(node => node.type === 'img').props.src, '/brand/coin.webp')
      assert.doesNotMatch(JSON.stringify(tree().map(node => node.props)), /店内|店外/)
      assert.deepEqual(buttons().map(button => button.disabled), [source === cached, source === cached, true])
    }
    assert.equal([...cache.values()][0], saved)
  }
})

test('调整刷新间隔沿用上次完成时间，手动刷新仍可立即执行', async t => {
  const view = setup(t)
  const market = view.start()
  await settle()
  market.setMinutes(15)
  t.mock.timers.tick(600000)
  await settle()
  assert.equal(view.calls.length, 3)
  market.setMinutes(10)
  await settle()
  assert.equal(view.calls.length, 6)
  market.refresh()
  await settle()
  assert.equal(view.calls.length, 9)
})

test('暂停半小时和修改间隔均不触发请求，过期缓存清除，恢复时只刷新一次', async t => {
  const view = setup(t, noon - 1000)
  const controller = view.start()
  await settle()
  controller.pause()
  controller.setMinutes(10)
  t.mock.timers.tick(30 * 60000)
  await settle()
  assert.equal(view.calls.length, 3)
  assert.equal(view.cache.size, 2)
  assert.deepEqual(view.rows.map(row => row.section), ['consignments', 'shop'])
  controller.resume()
  controller.resume()
  await settle()
  assert.equal(view.calls.length, 6)
  assert.equal(view.rows.length, 3)
  controller.pause()
  controller.refresh()
  await settle()
  assert.deepEqual(view.calls.slice(6), sections.map(s => [s, true]))
  t.mock.timers.tick(30 * 60000)
  assert.equal(view.calls.length, 9)
})

test('手动刷新后隐藏跨期，迟到结果不能复活缓存，唤醒后仅菜市绕过缓存', async t => {
  const view = setup(t, noon - 1000)
  const controller = view.start()
  await settle()
  const delayed = Promise.withResolvers()
  view.read = section => section === 'crops' ? delayed.promise : data(section)
  controller.refresh()
  controller.pause()
  await settle()
  t.mock.timers.tick(1000)
  delayed.resolve(data('crops', noon - 5000))
  await settle()
  assert.equal(view.rows.length, 2)
  assert.equal(view.cache.size, 2)
  assert.equal(view.calls.length, 6)
  view.read = section => data(section)
  controller.resume()
  await settle()
  assert.deepEqual(view.calls.slice(6), [['crops', true]])
  assert.equal(view.rows.length, 3)
})
