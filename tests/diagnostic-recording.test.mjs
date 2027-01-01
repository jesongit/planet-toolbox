import test from 'node:test'
import assert from 'node:assert/strict'
import { useRecording } from '../src/diagnostic-recording.ts'

const idle = { id: 0, phase: 'idle', remaining: 0, canFinish: false, retryIn: null }
const running = { ...idle, id: 1, phase: 'recording', remaining: 180 }

test('录制与本地开关独立，首分钟不能提前结束，切页恢复，取消不上传', async t => {
  const calls = []
  let state = idle
  const ui = useRecording(async (cmd, args) => {
    assert.equal(cmd, 'diagnostics_recording')
    calls.push(args)
    if (args.action === 'start') state = running
    if (args.action === 'cancel') state = { ...idle, id: 1 }
    return state
  })
  t.after(() => ui.setVisible(false))
  await ui.setVisible(true)
  assert.equal(ui.minutes.value, 3)
  for (const n of [0, 11, 1.5]) {
    ui.minutes.value = n
    await ui.act('start')
  }
  ui.minutes.value = 3
  await Promise.all([ui.act('start'), ui.act('start')])
  assert.equal(ui.clock.value, '03:00')
  await ui.act('finish')
  await ui.setVisible(false)
  state = { ...running, remaining: 59, canFinish: true }
  await ui.setVisible(true)
  assert.equal(ui.clock.value, '00:59')
  await ui.act('cancel')
  assert.deepEqual(calls, [{action:'status'}, {action:'start',id:0,minutes:3}, {action:'status'}, {action:'cancel',id:1}])
  assert.match(ui.feedback.value, /未上传/)
})

test('到时由原生上传，页面仅查询，退避期间禁止重试，到期手动重试', async t => {
  const actions = []
  let state = { ...running, phase:'uploading' }
  const ui = useRecording(async (_, {action}) => {
    actions.push(action)
    return state
  })
  t.after(() => ui.setVisible(false))
  await ui.setVisible(true)
  await ui.act('cancel')
  await ui.act('start')
  state = { ...idle, id: 1, phase:'failed', retryIn:60 }
  await ui.act('status')
  await ui.act('retry')
  assert.equal(ui.available.value, false)
  state = { ...state, retryIn:0 }
  await ui.act('status')
  state = { ...idle, phase:'success', reportId:'XJ-8K3M7P2Q' }
  await ui.act('retry')
  assert.deepEqual(actions, ['status','status','status','retry'])
  assert.equal(ui.recording.value.reportId, 'XJ-8K3M7P2Q')
  const clipboard = []
  const previous = Object.getOwnPropertyDescriptor(navigator, 'clipboard')
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async text => clipboard.push(text) } })
  t.after(() => { if (previous) Object.defineProperty(navigator, 'clipboard', previous); else delete navigator.clipboard })
  await ui.copyId()
  assert.deepEqual(clipboard, ['XJ-8K3M7P2Q'])
  assert.match(ui.feedback.value, /已复制/)
})

test('离开后忽略迟到结果，异常不回显原始错误', async t => {
  let resolve
  const ui = useRecording(async () => new Promise(done => { resolve = done }))
  const read = ui.setVisible(true)
  ui.setVisible(false)
  resolve(running)
  await read
  assert.equal(ui.recording.value, undefined)
  const bad = useRecording(async () => { throw Error('secret') })
  t.after(() => bad.setVisible(false))
  await bad.setVisible(true)
  assert.doesNotMatch(bad.error.value, /secret/)
  assert.equal(bad.available.value, false)
})
