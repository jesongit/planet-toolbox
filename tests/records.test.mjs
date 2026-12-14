import test from 'node:test'
import assert from 'node:assert/strict'
import { readDaily, toggleDaily } from '../src/daily.ts'
import { readReminder } from '../src/fertilizer.ts'

// Only synthetic records. Do not use Node's optional persistent localStorage.
const legacy = new Map()
Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
  getItem: key => legacy.get(key) ?? null,
  setItem: (key, data) => legacy.set(key, data),
} })
const { createRecord, flushRecords } = await import('../src/records.ts')
const old = JSON.stringify({ deadline: 123, recent: [10] })
const current = JSON.stringify({ deadline: null, recent: [20] })
function memory(value = null) {
  return {
    value, writes: 0,
    async read() { return this.value },
    async write(expected, data) {
      assert.equal(expected, this.value)
      this.writes++
      this.value = data
    },
  }
}

test('首次迁移保留旧值，重开只读原生，丢失后禁止旧值复活', async () => {
  const native = memory()
  legacy.set('migration', old)
  const open = () => createRecord('migration', readReminder, native)
  const first = open()
  assert.equal(await first.ready, true)
  assert.equal(native.value, old)
  assert.equal(native.writes, 1)
  await first.update(() => JSON.parse(current))
  assert.equal(legacy.get('migration'), old)
  const second = open()
  assert.equal(await second.ready, true)
  assert.deepEqual(second.read(), JSON.parse(current))
  native.value = null
  const lost = open()
  assert.equal(await lost.ready, false)
  await assert.rejects(lost.update(() => readReminder(null)))
  assert.equal(native.writes, 2)
})

test('WebView 不可用时已有原生记录仍可保存，首次迁移则暂停', async () => {
  const denied = () => { throw Error('denied') }
  const native = memory(current)
  const store = createRecord('disabled', readReminder, native, denied)
  assert.equal(await store.ready, true)
  await store.update(() => JSON.parse(old))
  assert.equal(native.value, old)
  assert.equal(await createRecord('disabled', readReminder, memory(), denied).ready, false)
})

test('损坏、读取失败、迁移失败或读回不一致均禁止后续空写', async () => {
  const fail = async () => { throw Error('denied') }
  const cases = [memory('{'), memory('[]'), { ...memory(), read: fail }, { ...memory(), write: fail },
    { ...memory(), async write() { this.value = current } }, memory()]
  for (const [index, native] of cases.entries()) {
    const key = `bad-${index}`
    legacy.set(key, index === cases.length - 1 ? 'null' : old)
    const store = createRecord(key, readReminder, native)
    assert.equal(await store.ready, false)
    assert.throws(store.read)
    await assert.rejects(store.update(() => readReminder(null)))
    assert.equal(native.writes, 0)
  }
})

test('异步日常更新依次合并，保存失败不污染下一次，退出等待队列完成', async () => {
  const native = memory()
  const store = createRecord('daily', readDaily, native)
  assert.equal(await store.ready, true)
  const barrier = Promise.withResolvers()
  const first = store.update(state => toggleDaily(state, 'a', false), () => barrier.promise)
  const aborted = store.update(state => toggleDaily(state, 'b', false), async () => false)
  const last = store.update(state => toggleDaily(state, 'c', false))
  const pending = flushRecords()
  assert.equal(native.writes, 0)
  barrier.resolve(true)
  await pending
  await first
  await assert.rejects(aborted)
  await last
  assert.deepEqual(store.read().done, ['a', 'c'])
  assert.equal(native.writes, 2)
  const write = native.write
  native.write = async () => { throw Error('full') }
  await assert.rejects(store.update(state => toggleDaily(state, 'd', false)))
  native.write = write
  await store.update(state => toggleDaily(state, 'e', false))
  assert.deepEqual(JSON.parse(native.value).done, ['a', 'c', 'e'])
})
