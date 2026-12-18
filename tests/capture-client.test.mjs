import assert from 'node:assert/strict'
import test from 'node:test'
import { scanFrame, stopCapture, warmCapture } from '../src/capture-client.ts'
import { items } from '../src/recognition-items.ts'

function mockWorker(t) {
  const previous = globalThis.Worker, instances = []
  globalThis.Worker = class {
    messages = []
    constructor() { instances.push(this) }
    terminate() { this.stopped = true }
    postMessage(message, transfer) { this.messages.push(structuredClone(message, { transfer })) }
    reply(data) { this.onmessage({ data }) }
  }
  t.after(() => {
    stopCapture()
    if (previous === undefined) delete globalThis.Worker
    else globalThis.Worker = previous
  })
  return instances
}

test('预热与手动、自动识别复用 Worker，转移原帧，乱序响应不串单', async t => {
  const instances = mockWorker(t)
  const warm = warmCapture(), frame = new ArrayBuffer(400)
  const auto = scanFrame(frame, true), manual = scanFrame(new ArrayBuffer(128), false)
  assert.equal(instances.length, 1)
  const [worker] = instances
  assert.equal(frame.byteLength, 400)
  assert.deepEqual(worker.messages, [{ items }])
  worker.reply({ ready: true })
  await Promise.resolve()
  assert.equal(frame.byteLength, 0)
  const [, init, first, second] = worker.messages
  assert.equal(init.frame, undefined)
  assert.equal(first.frame.byteLength, 400)
  assert.equal(first.auto, true)
  assert.equal(second.auto, false)
  const result = { kind: 'cooking', hits: [] }
  worker.reply({ id: second.id, result })
  worker.reply({ id: first.id })
  worker.reply({ id: init.id })
  await warm
  assert.equal(await auto, undefined)
  assert.deepEqual(await manual, result)
})

test('停止识别清理启动中及运行中的任务，旧响应不干扰重启，错误可重试', async t => {
  const instances = mockWorker(t)
  const pending = warmCapture()
  stopCapture()
  await assert.rejects(pending, /停止/)
  assert.ok(instances[0].stopped)
  const scan = scanFrame(new ArrayBuffer(20), false)
  instances[1].reply({ ready: true })
  await Promise.resolve()
  instances[1].onerror()
  await assert.rejects(scan, /停止/)
  assert.ok(instances[1].stopped)
  const warm = warmCapture()
  instances[2].reply({ ready: true })
  await Promise.resolve()
  const id = instances[2].messages[1].id
  instances[1].reply({ id })
  instances[2].reply({ id, error: '模板错误' })
  await assert.rejects(warm, /模板错误/)
  const retry = warmCapture()
  await Promise.resolve()
  instances[2].reply({ id: instances[2].messages[2].id })
  await retry
})
