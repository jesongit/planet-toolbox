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
