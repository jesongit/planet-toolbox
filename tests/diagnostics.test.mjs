import assert from 'node:assert/strict'
import test from 'node:test'
import { useDiagnostics } from '../src/diagnostics.ts'

const off = { enabled: false, cpu: null, memory: null, error: '' }
const on = { ...off, enabled: true }

test('调试开关默认关闭，进入设置只读原生状态，关闭后仍可打开目录', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const calls = []
  const ui = useDiagnostics(async (...args) => {
    calls.push(args)
    return args[1]?.enabled ? on : off
  })
  assert.deepEqual(ui.status.value, off)
  await ui.toggle()
  await ui.open()
  await ui.refresh()
  assert.deepEqual(calls, [])
  await ui.setActive(true)
  t.mock.timers.tick(15000)
  await ui.toggle()
  assert.deepEqual(ui.status.value, on)
  await ui.toggle()
  t.mock.timers.tick(15000)
  await ui.open()
  assert.deepEqual(calls, [
    ['diagnostics_status'], ['diagnostics_set', { enabled: true }],
    ['diagnostics_set', { enabled: false }], ['diagnostics_open'],
  ])
})

test('原生已启用时每五秒读取，慢查询不重叠，关闭后旧查询不能恢复轮询', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const slow = Promise.withResolvers()
  let count = 0
  const ui = useDiagnostics(async command => {
    if (command === 'diagnostics_set') return off
    return ++count === 1 ? on : slow.promise
  })
  await ui.setActive(true)
  t.mock.timers.tick(4999)
  assert.equal(count, 1)
  t.mock.timers.tick(15001)
  assert.equal(count, 2)
  await ui.toggle()
  slow.resolve({ ...on, cpu: 0, memory: 32 })
  await new Promise(resolve => setImmediate(resolve))
  t.mock.timers.tick(10000)
  assert.equal(count, 2)
  assert.deepEqual(ui.status.value, off)
})

test('离开设置后停止刷新，重进时等待写入完成再读取，重复点击只发送一次', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const write = Promise.withResolvers()
  const sample = { ...on, cpu: 0, memory: 48.5, error: '写入失败' }
  let calls = 0
  const ui = useDiagnostics(async () => [off, write.promise, sample][calls++])
  await ui.setActive(true)
  const pending = ui.toggle()
  await ui.toggle()
  await ui.setActive(false)
  await ui.setActive(true)
  assert.equal(calls, 2)
  write.resolve(on)
  await pending
  assert.deepEqual(ui.status.value, sample)
  await ui.setActive(false)
  t.mock.timers.tick(30000)
  assert.equal(calls, 3)
})

test('采样停止但持久化标记清除失败时，允许再次主动关闭', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const retained = { ...on, error: '采样已停止，请重试关闭' }
  const calls = []
  const ui = useDiagnostics(async (command, args) => {
    if (command === 'diagnostics_status') return retained
    calls.push(args)
    return calls.length === 1 ? retained : off
  })
  await ui.setActive(true)
  await ui.toggle()
  assert.deepEqual(ui.status.value, retained)
  await ui.toggle()
  assert.deepEqual(calls, [{ enabled: false }, { enabled: false }])
  assert.deepEqual(ui.status.value, off)
})

test('首次读取失败后自动重试，离开设置取消重试，恢复关闭状态后不再轮询', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  let calls = 0
  const ui = useDiagnostics(async () => {
    if (++calls < 3) throw new Error('unavailable')
    return off
  })
  await ui.setActive(true)
  await ui.setActive(false)
  t.mock.timers.tick(5000)
  assert.equal(calls, 1)
  await ui.setActive(true)
  assert.ok(ui.readError.value)
  t.mock.timers.tick(5000)
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(ui.ready.value, true)
  assert.equal(ui.readError.value, '')
  t.mock.timers.tick(10000)
  assert.equal(calls, 3)
})

test('接口失败时禁用并可重试，切换失败重新核对原生状态，目录错误独立反馈', async () => {
  let calls = 0
  const ui = useDiagnostics(async command => {
    if (!calls++) throw new Error('unavailable')
    if (command === 'diagnostics_set') throw '保存失败'
    if (command === 'diagnostics_open') throw '打开失败'
    return off
  })
  await ui.setActive(true)
  assert.equal(ui.ready.value, false)
  assert.ok(ui.readError.value)
  await ui.toggle()
  assert.equal(calls, 1)
  await ui.refresh()
  assert.equal(ui.readError.value, '')
  await ui.toggle()
  assert.equal(calls, 4)
  assert.equal(ui.actionError.value, '保存失败')
  assert.deepEqual(ui.status.value, off)
  await ui.open()
  assert.equal(ui.actionError.value, '打开失败')
})
