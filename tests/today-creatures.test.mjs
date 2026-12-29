import test from 'node:test'
import assert from 'node:assert/strict'
import { effectScope } from 'vue'

const key = 'creatures:41002'
const other = 'creatures:41003'
const fish = { key, name: '草鱼', kind: 'creatures', max: 4 }
const trout = { ...fish, key: other, name: '虹鳟' }
const reset = Date.parse('2026-12-17T06:00:00+08:00')
const day = Math.floor((reset + 7200000) / 86400000)
const old = { marks: { [key]: 1 }, fixed: [key], recent: [other] }
const grass = stars => ({ name: fish.name, stars })
const rainbow = stars => ({ name: trout.name, stars })
const updates = []
const owner = JSON.stringify({ uid: '001234567' })
let raw, write, timer, now, failIsland
const events = new EventTarget()
globalThis.isTauri = true
globalThis.window = Object.assign(events, {
  setTimeout(callback, delay) { timer = { callback, delay }; return 1 },
  clearTimeout() { timer = undefined },
  __TAURI_INTERNALS__: {
    async invoke(command, args) {
      if (command === 'journal_event') return
      if (command === 'island_creatures') {
        if (failIsland) throw Error('island')
        updates.push(structuredClone(args))
        return
      }
      if (command === 'read_record' && args.name === 'journal-owner') return owner
      if (command === 'read_record') return args.name === 'journal' ? raw : null
      assert.equal(command, 'write_record')
      assert.equal(args.name, 'journal')
      assert.equal(args.expected, raw)
      await write?.(JSON.parse(args.data))
      raw = args.data
    },
  },
})
globalThis.document = new EventTarget()
Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
  getItem: key => key === 'xingjian.toolbox.shop.profile' ? owner : null, setItem() {},
} })
const { useJournal, readJournal } = await import('../src/components/useJournal.ts')
const settle = () => new Promise(resolve => setImmediate(resolve))
function open(t) {
  const scope = effectScope()
  t.after(() => scope.stop())
  return scope.run(() => useJournal(() => {}))
}
test.beforeEach(t => {
  raw = JSON.stringify(old)
  updates.length = 0
  write = undefined
  failIsland = false
  now = reset
  t.mock.method(Date, 'now', () => now)
})

test('今日只统计右侧自动录入，点星、点击 MAX、Alt+W 和同步均不计入，重开恢复', async t => {
  const state = open(t)
  assert.ok(await state.ready)
  assert.deepEqual(updates, [{ day, entries: [] }])
  assert.deepEqual(JSON.parse(raw), old)
  assert.ok(await state.record(fish, 2))
  assert.ok(await state.restore({ [key]: 3, [other]: 1 }, true, undefined, 'manual-capture'))
  assert.deepEqual(updates, [{ day, entries: [] }])
  assert.ok(await state.record(fish, 4, 'badge'))
  assert.equal(JSON.parse(raw).todayCreatures, undefined)
  const count = updates.length
  assert.ok(await state.record(fish, 1))
  assert.ok(await state.record(fish, 0))
  assert.ok(await state.restore({ [other]: 1, 'cooking:2110024': 4 }, true, undefined, 'manual-capture'))
  assert.equal(updates.length, count)
  assert.ok(await state.restore({ [key]: 1, [other]: 1 }, true, () => true, 'auto-unlock'))
  assert.deepEqual(updates.at(-1), { day, entries: [grass(1)] })
  assert.ok(await state.restore({ [key]: 1, [other]: 4 }, true, () => true, { radiantKey: other }))
  const expected = { day, entries: [rainbow(4), grass(1)] }
  assert.ok(await state.restore({ [key]: 3, [other]: 4 }, true, undefined, 'manual-capture'))
  assert.ok(await state.record(fish, 4, 'badge'))
  assert.deepEqual(updates.at(-1), expected)
  assert.ok(await state.restore({ [key]: 4 }, true, undefined, 'uid-sync'))
  assert.ok(await state.restore({}, true, undefined, 'manual-capture', [key, other]))
  assert.deepEqual(JSON.parse(raw).todayCreatures, expected)
  assert.deepEqual(JSON.parse(raw).marks, {})
  const reopened = open(t)
  assert.ok(await reopened.ready)
  assert.deepEqual(updates.at(-1), expected)
})

test('同名生物跨图鉴编号只占一行，保留最高星并允许后续焕彩', async t => {
  const state = open(t)
  await state.ready
  const marks = { 'creatures:43017': 3, 'creatures:48003': 1 }
  assert.ok(await state.restore({ 'creatures:43017': 3 }, true, () => true, 'auto-unlock'))
  assert.ok(await state.restore(marks, true, () => true, 'auto-unlock'))
  assert.deepEqual(updates.at(-1), { day, entries: [{ name: '正直爱洁蟹', stars: 3 }] })
  assert.ok(await state.restore({ ...marks, 'creatures:48003': 4 }, true, () => true, { radiantKey: 'creatures:48003' }))
  assert.deepEqual(updates.at(-1), { day, entries: [{ name: '正直爱洁蟹', stars: 4 }] })
})

test('同一事务提交，取消、冲突和写入失败不推送，浮窗故障不影响手账成功', async t => {
  const state = open(t)
  await state.ready
  const gate = Promise.withResolvers()
  const started = Promise.withResolvers()
  write = next => { started.resolve(next); return gate.promise }
  const popup = state.restore({ [key]: 3 }, true, () => true, 'auto-unlock')
  const stale = state.restore({ [other]: 2 }, true, () => true, 'auto-unlock')
  const pending = await started.promise
  assert.equal(pending.marks[key], 3)
  assert.deepEqual(pending.todayCreatures, { day, entries: [grass(3)] })
  assert.deepEqual(updates, [{ day, entries: [] }])
  assert.deepEqual(JSON.parse(raw), old)
  gate.resolve()
  assert.ok(await popup)
  assert.equal(await stale, false)
  assert.equal(await state.restore({ [key]: 3, [other]: 2 }, true, () => false, 'auto-unlock'), false)
  write = () => { throw Error('full') }
  assert.equal(await state.restore({ [key]: 3, [other]: 3 }, true, () => true, 'auto-unlock'), false)
  assert.deepEqual(updates, [{ day, entries: [] }, { day, entries: [grass(3)] }])
  assert.deepEqual(JSON.parse(raw), pending)
  write = undefined
  failIsland = true
  assert.ok(await state.restore({ [key]: 4 }, true, () => true, { radiantKey: key }))
  await settle()
  assert.deepEqual(JSON.parse(raw).todayCreatures, { day, entries: [grass(4)] })
  assert.equal(state.warning.value, '')
  failIsland = false
  events.dispatchEvent(new Event('focus'))
  await settle()
  assert.deepEqual(updates.at(-1), { day, entries: [grass(4)] })
})

test('北京时间零点仍是上一游戏日，06:00 定时清空，休眠后按实际日期恢复', async t => {
  now = reset - 6 * 3600000
  const state = open(t)
  await state.ready
  assert.ok(await state.restore({ [key]: 3 }, true, () => true, 'auto-unlock'))
  assert.deepEqual(updates.at(-1), { day: day - 1, entries: [grass(3)] })
  assert.equal(timer.delay, 6 * 3600000)
  now = reset - 1
  events.dispatchEvent(new Event('focus'))
  assert.equal(timer.delay, 1)
  now = reset
  timer.callback()
  await settle()
  assert.deepEqual(updates.at(-1), { day, entries: [] })
  assert.equal(readJournal(raw).todayCreatures, undefined)
  assert.ok(await state.restore({ [key]: 3, [other]: 1 }, true, () => true, 'auto-unlock'))
  assert.deepEqual(JSON.parse(raw).todayCreatures, { day, entries: [rainbow(1)] })
  now += 2 * 86400000
  document.dispatchEvent(new Event('visibilitychange'))
  await settle()
  assert.deepEqual(updates.at(-1), { day: day + 2, entries: [] })
})

test('损坏的统计拒绝写回，UID 同步与重复点星不计入今日统计', async t => {
  for (const entries of [[grass(0)], [grass(5)], [grass(2), grass(3)], [null]]) {
    assert.throws(() => readJournal(JSON.stringify({ ...old, todayCreatures: { day, entries } })))
  }
  const state = open(t)
  await state.ready
  assert.ok(await state.restore({ [key]: 3, [other]: 4 }, true, undefined, 'uid-sync'))
  assert.ok(await state.record(fish, 3))
  assert.deepEqual(updates, [{ day, entries: [] }])
  assert.equal(JSON.parse(raw).todayCreatures, undefined)
})

test('旧版当天统计保留，手动录入不能修改或重排已有名单', async t => {
  const existing = { day, entries: [rainbow(2), grass(1)] }
  raw = JSON.stringify({ ...old, todayCreatures: existing })
  const state = open(t)
  await state.ready
  assert.ok(await state.record(fish, 2))
  assert.ok(await state.restore({ [key]: 4, [other]: 3 }, true, () => true, 'manual-capture'))
  assert.deepEqual(updates, [existing])
  assert.deepEqual(JSON.parse(raw).todayCreatures, existing)
})
