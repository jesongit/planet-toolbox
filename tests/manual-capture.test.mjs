import test from 'node:test'
import assert from 'node:assert/strict'
import { createManualCapture } from '../src/manual-capture.ts'

function setup() {
  const state = { available: true, releases: [], reports: [], frames: [], fallbacks: [] }
  const capture = createManualCapture({
    available: () => state.available,
    run: async (token, current) => {
      state.frames.push(token)
      return state.run(token, current)
    },
    report: message => state.reports.push(message),
    finish: async (token, message) => {
      state.releases.push([token, message])
      if (state.fail) throw Error('IPC 失败')
    },
    fallback: message => state.fallbacks.push(message),
  })
  return Object.assign(state, capture)
}

test('更新中收到 Alt+W，直接释放请求，不取帧、不提示', async () => {
  const s = setup()
  s.available = false
  await s.receive(1)
  assert.deepEqual(s.releases, [[1, '']])
  assert.deepEqual(s.frames, [])
  assert.deepEqual(s.reports, [])
})

test('更新或卸载立即释放截图，旧异步任务不再保存、通知或清理新请求', async () => {
  const s = setup()
  const old = Promise.withResolvers(), next = Promise.withResolvers()
  const writes = []
  s.run = async (token, current) => {
    await (token === 1 ? old : next).promise
    if (current()) writes.push(token)
    return '已保存'
  }
  const first = s.receive(1)
  await s.receive(1)
  assert.deepEqual(s.frames, [1])
  s.available = false
  s.cancel()
  s.cancel()
  assert.deepEqual(s.releases, [[1, '']])
  s.available = true
  const second = s.receive(2)
  old.resolve()
  await first
  assert.ok(s.busy())
  assert.deepEqual(s.reports, [])
  next.resolve()
  await second
  assert.deepEqual(writes, [2])
  assert.deepEqual(s.releases, [[1, ''], [2, '已保存']])
  assert.deepEqual(s.reports, ['已保存'])
})

test('取帧或手账失败也只结束一次，清理 IPC 异常回退本地提示', async () => {
  const s = setup()
  s.run = () => { throw Error('手账保存失败') }
  s.fail = true
  await s.receive(4)
  assert.deepEqual(s.releases, [[4, '图鉴未导入\n手账保存失败']])
  assert.deepEqual(s.fallbacks, s.reports)
  assert.equal(s.busy(), false)
})

test('持续录入首帧、停留、翻页、翻回及新一轮按实际提交去重', async () => {
  const { publishOnce } = await import('../src/manual-capture.ts')
  const profile = { nick: '测试', uid: '0001', starCode: 'ABC12345' }
  const sent = [], reports = [], outcomes = []
  let items
  const capture = createManualCapture({
    available: () => true,
    run: async (_, current, task) => publishOnce(task, { tab: '缤纷园艺', items }, profile,
      async (_, ids) => {
        assert.ok(current())
        sent.push(ids)
        if (ids.includes(4)) throw Error('未收到回执')
      }),
    report: message => reports.push(message),
    finish: async (_, __, outcome) => { outcomes.push(outcome) },
  })
  const scan = (token, runId, ...ids) => {
    items = ids.map(itemId => ({ itemId, name: '商品' + itemId, price: 1 }))
    return capture.receive(token, runId)
  }
  await scan(1, 1, 1, 2, 2, 30212)
  await scan(2, 1, 2, 1, 30212)
  await scan(3, 1, 2)
  await scan(4, 1, 2, 3)
  await scan(5, 1, 1, 2, 2)
  await scan(6, 1, 4)
  await scan(7, 1, 4, 30212)
  await scan(8, 8, 4)
  await scan(9, 8, 30212, 30213)
  await scan(10, 8, 30212, 30213)
  await scan(11, 11, 30212, 30213)
  assert.deepEqual(sent, [[1, 2], [3], [4], [4]])
  assert.deepEqual(outcomes, ['published', 'duplicate', 'duplicate', 'published', 'duplicate', 'publish_failed',
    'duplicate', 'publish_failed', 'shop_common', 'duplicate', 'shop_common'])
  assert.equal(reports.length, 6)
  assert.match(reports[4], /常驻商品.*跳过/)
  assert.equal(reports[4],reports[5])
  assert.match(reports[0], /商品2（2格）/)
  assert.match(reports[2], /未确认/)
})

test('停止时只取消对应帧，上一轮迟到的取消事件不能中断新一轮', async () => {
  const s = setup()
  const old = Promise.withResolvers(), fresh = Promise.withResolvers()
  s.run = async (token, current) => {
    await (token === 2 ? old : fresh).promise
    assert.equal(current(), token === 3)
    return '完成'
  }
  const pending = s.receive(2, 1)
  s.cancel(2)
  const next = s.receive(3, 3)
  s.cancel(2)
  old.resolve()
  await pending
  assert.ok(s.busy())
  fresh.resolve()
  await next
  assert.deepEqual(s.releases, [[2, ''], [3, '完成']])
  assert.deepEqual(s.reports, ['完成'])
})
