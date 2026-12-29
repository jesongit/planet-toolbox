import test from 'node:test'
import assert from 'node:assert/strict'

const data = new Map()
const legacy = new Map()
const profileKey = 'xingjian.toolbox.shop.profile'
const profile = { uid: '001234567' }
function resetLegacy() {
  legacy.clear()
  legacy.set(profileKey, JSON.stringify(profile))
}
test.beforeEach(resetLegacy)
let beforeWrite
Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
  getItem: key => legacy.get(key) ?? null,
  setItem: (key, value) => legacy.set(key, value),
} })
globalThis.isTauri = true
globalThis.window = { __TAURI_INTERNALS__: {
  async invoke(command, { name, expected, data: value }) {
    if (command === 'island_creatures' || command === 'journal_event') return
    if (command === 'read_record') return data.get(name) ?? null
    assert.equal(command, 'write_record')
    await beforeWrite?.()
    assert.equal(expected, data.get(name) ?? null)
    data.set(name, value)
  },
} }
const { useJournal, readJournal } = await import('../src/components/useJournal.ts')
const key = ['xingjian', 'toolbox', 'journal', 'v1'].join('.')
const item = { key: 'test:1', name: '测试', max: 3 }
const other = { ...item, key: 'test:2' }
const empty = { marks: {}, fixed: [], recent: [] }

test('损坏手账与旧版失效标记不能被空手账写回', async () => {
  for (const broken of [null, { ...empty, marks: { 'test:1': 5 } }, { ...empty, fixed: [2] }]) {
    const raw = JSON.stringify(broken)
    assert.throws(() => readJournal(raw))
    data.set('journal', raw)
    legacy.set(key, JSON.stringify(empty))
    const state = useJournal(() => {})
    assert.equal(await state.ready, false)
    assert.equal(await state.record(item, 1), false)
    assert.equal(await state.restore({}), false)
    assert.match(state.warning.value, /暂停写入/)
    assert.equal(data.get('journal'), raw)
  }
})

test('迁移手账后连点固定、最近、手动修改按序提交，旧截图结果不能覆盖手动修改', async () => {
  data.clear()
  const initial = JSON.stringify({ ...empty, marks: { 'test:1': 1 } })
  legacy.set(key, initial)
  const state = useJournal(() => {})
  assert.equal(await state.restore({}), false)
  assert.equal(await state.ready, true)
  assert.deepEqual(JSON.parse(data.get('journal-owner')), profile)
  assert.equal(data.get('journal'), initial)
  const wait = Promise.withResolvers()
  beforeWrite = () => wait.promise
  const manual = state.record(item, 3)
  const stale = state.restore({ 'test:1': 2 }, true, async () => true)
  const pins = [state.toggleFixed(item), state.toggleFixed(other)]
  const recent = state.remember(other)
  assert.equal(state.marks.value[item.key], 1)
  wait.resolve()
  assert.equal(await manual, true)
  assert.equal(await stale, false)
  await Promise.all([...pins, recent])
  assert.deepEqual(JSON.parse(data.get('journal')), {
    marks: { 'test:1': 3 }, fixed: [other.key, item.key], recent: [other.key, item.key],
  })
  assert.equal(legacy.get(key), initial)
  assert.equal(await state.restore({}, true, async () => false), false)
  assert.equal(state.warning.value, '')
  beforeWrite = () => { throw Error('full') }
  assert.equal(await state.record(item, 0), false)
  assert.match(state.warning.value, /保存失败/)
  assert.equal(state.marks.value[item.key], 3)
  beforeWrite = undefined
  resetLegacy()
  const reopened = useJournal(() => {})
  assert.equal(await reopened.ready, true)
  assert.equal(reopened.marks.value[item.key], 3)
  assert.deepEqual(reopened.fixed.value, [other.key, item.key])
})
