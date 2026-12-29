import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createAutoUnlock } from '../src/autoUnlock.ts'

const fish = (value = 1) => ({ kind: 'creatures', hits: [{ name: '美丽月蝶鱼', key: 'creatures:1', value }] })
function fixture(overrides = {}) {
  const state = { time: 0, marks: { 'other:99': 1 }, available: true, scan: fish(), saves: 0, messages: [], finished: [], events: [] }
  const io = {
    available: () => state.available,
    take: async token => Uint32Array.of(token).buffer,
    scan: async () => state.scan,
    readable: async () => true,
    valid: async () => true,
    finish: async (token, message, outcome, identity, confirmed) => {
      state.events.push({ token, message, outcome, identity, confirmed })
      state.finished.push(token)
      if (['saved', 'existing', 'error'].includes(outcome) && confirmed) state.messages.push(message)
      return true
    },
    marks: () => state.marks,
    save: next => { state.saves++; state.marks = next; return true },
    ...overrides,
  }
  return Object.assign(state, createAutoUnlock(io, () => state.time))
}

test('未填写 UID 时明确提示且暂停自动写入，同一弹窗只提示一次', async () => {
  const message = '请先在「设置 → 个人」填写 UID'
  const f = fixture({readable:async() => false,readError:() => message})
  await f.receive(1)
  await f.receive(2)
  assert.equal(f.saves,0)
  assert.deepEqual(f.messages,[message])
  assert.deepEqual(f.marks,{'other:99':1})
})

test('植物解锁只接收连续两帧同一条目，保留手账且不授星、不重复写', async () => {
  const f = fixture()
  const before = { 'creatures:1': 4, 'cooking:42': 4, 'furniture:1525': 1 }
  f.marks = Object.freeze(before)
  const rice = { name: '瘦小水稻', key: 'crops:120033', value: 1 }
  const plant = { kind: 'plants', hits: [rice] }
  let token = 0
  for (const scan of [{ ...plant, record: true }, { ...plant, hits: [{ ...rice, value: 2 }] },
    { ...plant, hits: [{ name: '白百合', key: 'flowers:50194', value: 1 }] }, plant]) {
    f.scan = scan
    await f.receive(++token)
    assert.equal(f.saves, 0)
  }
  await f.receive(++token)
  await f.receive(++token)
  assert.deepEqual(f.marks, { ...before, [rice.key]: 1 })
  assert.equal(f.saves, 1)
  assert.deepEqual(f.messages, ['已录入植物 1 个　新增 瘦小水稻'])
})

test('连续家具解锁按条目独立双帧确认，切换、单帧和重复解锁不额外写入', async () => {
  const f = fixture()
  const before = { 'creatures:1': 4, 'cooking:42': 4 }
  f.marks = Object.freeze(before)
  const chair = { name: '菇木小圆凳', key: 'furniture:1525', value: 1 }
  const projector = { name: '专业放映机', key: 'furniture:2532', value: 1 }
  const lamp = { name: '专业拍摄补光灯', key: 'furniture:2531', value: 1 }
  const cart = { name: '海岸边爆米花车', key: 'furniture:2530', value: 1 }
  let token = 0
  for (const [hit, count] of [[chair,0],[chair,1],[projector,1],[projector,2],
    [lamp,2],[cart,2],[lamp,2],[lamp,3],[chair,3],[chair,3]]) {
    f.scan = { kind: 'furniture', hits: [hit] }
    f.time += 200
    await f.receive(++token)
    assert.equal(f.saves, count)
    assert.equal(f.events.filter(e => e.outcome === 'saved').length, count)
  }
  assert.deepEqual(f.marks, { ...before, [chair.key]: 1, [projector.key]: 1, [lamp.key]: 1 })
  assert.deepEqual(f.messages.slice(0,3), [chair, projector, lamp].map(item => '已录入家具 1 个　新增 ' + item.name))
  assert.equal(f.messages[3], '已录入家具 0 个\n未录入 1 个　已有 菇木小圆凳')
})

const beetle = { name: '波纹扁角叶甲', key: 'creatures:44139', value: 3 }
const minnow = { name: '马口鱼', key: 'creatures:41061', value: 3 }
const record = hit => ({ kind: 'creatures', record: true, hits: [hit] })

test('焕彩只授权连续两帧一致的生物键，普通四星、混合标题和非生物不写入', async () => {
  const shiny = { kind: 'creatures', radiant: true, hits: [{ ...beetle, value: 4 }] }
  const f = fixture({ save: async (next, valid, key) => {
    assert.equal(key, beetle.key)
    assert.ok(await valid())
    f.marks = next; f.saves++; return true
  } })
  f.marks = { [beetle.key]: 3, [minnow.key]: 4 }
  let token = 0
  for (const bad of [fish(4), { ...shiny, record: true }, { ...shiny, kind: 'plants' }, { ...fish(3), radiant: true }]) {
    f.scan = bad
    await f.receive(++token); await f.receive(++token)
  }
  for (const scan of [shiny, 'unresolved', { ...fish(4), radiant: true }, shiny]) {
    f.scan = scan; await f.receive(++token)
  }
  assert.equal(f.saves, 0)
  await f.receive(++token); await f.receive(++token)
  assert.equal(f.saves, 1)
  assert.deepEqual(f.marks, { [beetle.key]: 4, [minnow.key]: 4 })
  assert.equal(f.messages.length, 1)
  assert.match(f.messages[0], /波纹扁角叶甲 焕彩/)
})

test('破纪录按实际星数覆盖低星，切换标题或生物需重新确认，重复或较低星级不改写', async () => {
  const f = fixture()
  f.marks = Object.freeze({ [beetle.key]: 1, [minnow.key]: 2, 'cooking:42': 4 })
  f.scan = { kind: 'creatures', hits: [beetle] }
  await f.receive(1)
  f.scan = record(beetle)
  await f.receive(2)
  assert.equal(f.saves, 0)
  await f.receive(3)
  assert.equal(f.saves, 1)
  assert.match(f.messages[0], /已录入生物 1 个　升星 波纹扁角叶甲 3星/)
  f.scan = record(minnow)
  await f.receive(4)
  assert.equal(f.saves, 1)
  await f.receive(5)
  await f.receive(6)
  assert.match(f.messages[1], /已录入生物 1 个　升星 马口鱼 3星/)
  f.scan = record({ ...minnow, value: 2 })
  await f.receive(7)
  await f.receive(8)
  assert.deepEqual(f.marks, { [beetle.key]: 3, [minnow.key]: 3, 'cooking:42': 4 })
  assert.equal(f.saves, 2)
  assert.equal(f.messages.length, 2)
})

test('两帧之间或令牌复核期间手动删除、降星，同一破纪录弹窗不覆盖操作', async () => {
  for (const duringCheck of [true, false]) {
    const f = fixture({ valid: async () => { if (duringCheck) f.marks = {}; return true } })
    f.marks = { [minnow.key]: 2 }
    f.scan = record(minnow)
    await f.receive(1)
    if (!duringCheck) f.marks = { [minnow.key]: 1 }
    for (const id of [2, 3, 4]) await f.receive(id)
    assert.deepEqual(f.marks, duringCheck ? {} : { [minnow.key]: 1 })
    assert.equal(f.saves, 0)
    assert.equal(f.messages.length, 1)
    assert.match(f.messages[0], /手账已变化，未自动修改/)
  }
})

test('破纪录弹窗拒绝非生物或一星，读取手账失败反馈错误', async () => {
  const partial = fixture()
  partial.scan = record({ ...minnow, value: 1 })
  const invalid = fixture()
  invalid.scan = { kind: 'cooking', record: true, hits: [{ name: '炒鲜蔬', key: 'cooking:4', value: 1 }] }
  const unreadable = fixture({ marks: () => { throw Error('模拟读取失败') } })
  unreadable.scan = record(minnow)
  for (const f of [partial, invalid, unreadable]) {
    await f.receive(1)
    await f.receive(2)
    assert.equal(f.saves, 0)
    if (f === unreadable) assert.ok(f.messages.some(s => s.includes('手账读取失败')))
    else assert.deepEqual(f.messages, [])
  }
})

test('两条连续独立证据仅在新增或升星时保存，保留其它手账进度', async () => {
  const f = fixture()
  await f.receive(1)
  assert.equal(f.saves, 0)
  for (const id of [2, 3, 4]) await f.receive(id)
  assert.equal(f.saves, 1)
  assert.equal(f.messages.length, 1)
  assert.match(f.messages[0], /已录入生物 1 个　新增 美丽月蝶鱼 1星/)
  f.scan = fish(3)
  await f.receive(5)
  await f.receive(6)
  assert.match(f.messages[1], /已录入生物 1 个　升星 美丽月蝶鱼 3星/)
  f.scan = fish(2)
  await f.receive(7)
  await f.receive(8)
  assert.equal(f.saves, 2)
  assert.deepEqual(f.finished, [1, 2, 3, 4, 5, 6, 7, 8])
  assert.deepEqual(f.marks, { 'other:99': 1, 'creatures:1': 3 })
})

test('无命中、不确定、缺星、冲突、多条和熟练度结果中断确认，不产生即时提示', async () => {
  const other = { key: 'creatures:2', name: '银鱼', value: 1 }
  for (const scan of [undefined, fish(0), fish(4), fish(1.5), fish(2), { ...fish(), hits: [] },
    { ...fish(), hits: [other] }, { ...fish(), hits: [...fish().hits, other] }, { ...fish(), proficiency: true }]) {
    const f = fixture()
    await f.receive(1)
    f.scan = scan
    await f.receive(2)
    f.scan = fish()
    await f.receive(3)
    assert.equal(f.saves, 0)
    assert.deepEqual(f.messages, [])
    assert.deepEqual(f.finished, [1, 2, 3])
  }
})

test('重复、跳号、中断、过期、禁用及卸载不会把旧证据写入手账', async () => {
  for (const [first, second] of [[1, 1], [1, 3], [3, 2]]) {
    const f = fixture()
    await f.receive(first)
    await f.receive(second)
    assert.equal(f.saves, 0)
  }
  for (const change of [f => f.cancel(), f => { f.time = 1001 }, f => { f.available = false }]) {
    const f = fixture()
    await f.receive(1)
    change(f)
    await f.receive(2)
    assert.equal(f.saves, 0)
    assert.deepEqual(f.finished, [1, 2])
  }
})

test('原生令牌过期、读取或识别失败、持久化失败均不提示成功', async () => {
  const fail = async () => { throw Error('模拟失败') }
  for (const io of [{ take: fail }, { scan: fail }, { valid: fail }, { valid: async () => false }, { save: () => false }]) {
    const f = fixture(io)
    await f.receive(1)
    await f.receive(2)
    assert.deepEqual(f.marks, { 'other:99': 1 })
    assert.ok(f.messages.every(s => !/新增|升星/.test(s)))
    assert.deepEqual(f.finished, [1, 2])
  }
})

test('提交前复核时若收到 Alt+W 或状态变化，撤销正在处理的自动任务', async () => {
  for (const abort of [f => f.cancel(), f => { f.available = false }, f => { f.time += 1001 }]) {
    const pending = Promise.withResolvers()
    const started = Promise.withResolvers()
    const f = fixture({ valid: () => { started.resolve(); return pending.promise } })
    await f.receive(1)
    const active = f.receive(2)
    await started.promise
    const wait = abort(f)
    pending.resolve(true)
    await Promise.all([active, wait])
    assert.deepEqual(f.finished, [1, 2])
    assert.equal(f.saves, 0)
  }
})

test('复核结束后读取最新手账，避免覆盖用户并发升星或其它条目', async () => {
  const f = fixture({ valid: async () => { f.marks = { 'creatures:1': 3, 'other:2': 1 }; return true } })
  await f.receive(1)
  await f.receive(2)
  assert.deepEqual(f.marks, { 'creatures:1': 3, 'other:2': 1 })
  assert.equal(f.saves, 0)
})

test('同令牌重复投递只领取一次，新帧不等挂起的旧请求，旧结果不污染新候选', async () => {
  const pending = Promise.withResolvers()
  let count = 0
  const f = fixture({ take: async token => { count++; return token === 1 ? pending.promise : new ArrayBuffer(8) } })
  const active = f.receive(1)
  await f.receive(1)
  await f.receive(2)
  assert.equal(count, 2)
  assert.deepEqual(f.finished, [1, 2])
  pending.resolve(new ArrayBuffer(8))
  await active
  assert.equal(f.saves, 0)
  await f.receive(3)
  assert.equal(f.saves, 1)
  assert.deepEqual(f.finished, [1, 2, 3])
})

test('手动导入同步撤销挂起的自动识别，模板或清理不响应时依然立即返回', async () => {
  const started = Promise.withResolvers()
  const pending = Promise.withResolvers()
  const f = fixture({ scan: () => { started.resolve(); return pending.promise }, finish: () => new Promise(() => {}) })
  const active = f.receive(10)
  await started.promise
  assert.equal(f.cancel(), undefined)
  pending.resolve(fish())
  await active
  assert.equal(f.saves, 0)
})

test('手动清除不会被同一持续弹窗重加，弹窗消失或跳号后允许再次双帧确认', async () => {
  const f = fixture()
  await f.receive(1)
  await f.receive(2)
  f.marks = {}
  for (const token of [3, 4, 5]) await f.receive(token)
  assert.equal(f.saves, 1)
  assert.deepEqual(f.marks, {})
  await f.receive(7)
  assert.equal(f.saves, 1)
  await f.receive(8)
  assert.equal(f.saves, 2)
})

test('排队保存后重新复核原生令牌，已过期或取消的任务不能写入或提示成功', async () => {
  for (const cancel of [true, false]) {
    const queued = Promise.withResolvers(), release = Promise.withResolvers()
    let valid = true, writes = 0
    const f = fixture({ valid: async () => valid, save: async (_, canCommit) => {
      queued.resolve()
      await release.promise
      if (!await canCommit()) return false
      writes++
      return true
    } })
    await f.receive(1)
    const pending = f.receive(2)
    await queued.promise
    if (cancel) f.cancel()
    else valid = false
    release.resolve()
    await pending
    assert.equal(writes, 0)
    assert.deepEqual(f.messages, [])
    assert.deepEqual(f.finished, [1, 2])
  }
})

test('无标题保持静默，严格标题和单帧延后提示，后续成功覆盖，不因识别抖动重复提示', async () => {
  const f = fixture()
  for (const scan of [undefined, 'unresolved', fish(), fish(), 'unresolved', fish(), undefined]) {
    f.scan = scan
    await f.receive(f.events.length+1)
  }
  assert.deepEqual(f.events.map(e => e.outcome), ['none','candidate','candidate','saved','consumed','consumed','none'])
  assert.deepEqual(f.events.map(e => e.confirmed), [false,true,true,true,true,true,false])
  assert.match(f.events[1].message, /未能确认条目/)
  assert.match(f.events[2].message, /未获连续两帧确认\n美丽月蝶鱼，未修改手账/)
  assert.equal(f.events[2].identity, f.events[3].identity)
  assert.equal(f.messages.length, 1)
  assert.equal(f.saves, 1)
})

test('已有进度只提示一次，明确保留当前星级，离场后重新确认', async () => {
  for (const [level, label] of [[1,'1星'], [3,'3星'], [4,'焕彩']]) {
    const f = fixture()
    f.marks = { 'creatures:1': level }
    for (const id of [1,2,3,4]) await f.receive(id)
    const kept = level === 1 ? '' : `（保留${label}）`
    assert.deepEqual(f.messages, [`已录入生物 0 个\n未录入 1 个　已有 美丽月蝶鱼 1星${kept}`])
    assert.deepEqual(f.events.map(e => e.outcome), ['candidate','existing','consumed','consumed'])
    f.scan = undefined
    await f.receive(5)
    f.scan = fish()
    await f.receive(6)
    await f.receive(7)
    assert.equal(f.messages.length, 2)
    assert.equal(f.saves, 0)
  }
})

test('读取或保存失败只报一次，不能提前显示成功，原生拒绝授权时按过期处理', async () => {
  for (const [io, match] of [[{ readable: async () => false }, /读取失败/],
    [{ save: () => false }, /保存失败/], [{ save: async () => { throw Error() } }, /保存失败/]]) {
    const f = fixture(io)
    for (const id of [1,2,3,4]) await f.receive(id)
    assert.equal(f.messages.length, 1)
    assert.match(f.messages[0], match)
    assert.equal(f.events.at(-1).outcome, 'consumed')
    assert.deepEqual(f.marks, { 'other:99': 1 })
  }
  const f = fixture({ valid: async () => false })
  await f.receive(1)
  await f.receive(2)
  assert.equal(f.events[1].outcome, 'expired')
  assert.match(f.events[1].message, /超时/)
  assert.equal(f.saves, 0)
})

test('识别异常没有严格标题证据时仅交原生匹配旧候选，主动中断清除待提示', async () => {
  const f = fixture({ scan: async () => { throw Error('模拟 Worker 崩溃') } })
  await f.receive(1)
  assert.equal(f.events[0].outcome, 'error')
  assert.equal(f.events[0].confirmed, false)
  assert.match(f.events[0].message, /识别失败/)
  f.available = false
  await f.receive(2)
  assert.equal(f.events[1].outcome, 'cancel')
  assert.equal(f.events[1].message, '')
  assert.equal(f.messages.length, 0)
})
