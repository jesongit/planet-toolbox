import test from 'node:test'
import assert from 'node:assert/strict'
import { ratingBadge } from '../src/catalog-core.ts'

const fish = { kind: 'creatures', key: 'creatures:41001', name: '三色锦鲤', max: 4 }
const dish = { kind: 'cooking', key: 'cooking:2110024', name: '时鱼汤', max: 4 }
const events = []
const owner = JSON.stringify({ uid: '001234567' })
function badgeEvents() {
  assert.doesNotMatch(JSON.stringify(events), /001234567/)
  for (const event of events) assert.deepEqual(Object.keys(event).sort(), ['action', 'elapsedMs', 'runId'])
  return events.filter(event => !event.action.startsWith('account_'))
}
let raw, fail
globalThis.isTauri = true
globalThis.window = { __TAURI_INTERNALS__: {
  async invoke(cmd, args) {
    if (cmd === 'journal_event') return events.push(args)
    if (cmd === 'island_creatures') return
    if (cmd === 'read_record' && args.name === 'journal-owner') return owner
    if (cmd === 'read_record') return args.name === 'journal' ? raw : null
    assert.equal(cmd, 'write_record')
    assert.equal(args.name, 'journal')
    if (fail) throw Error('full')
    assert.equal(args.expected, raw)
    raw = args.data
  },
} }
Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
  getItem: key => key === 'xingjian.toolbox.shop.profile' ? owner : null, setItem() {},
} })
const { useJournal } = await import('../src/components/useJournal.ts')
test.beforeEach(() => {
  events.length = 0
  raw = JSON.stringify({ marks: {}, recent: [], fixed: [] })
  fail = false
})

test('三星才显示 MAX 或完美，点击点亮，再点清除，预览和其他分类没有徽章', () => {
  for (const [item, label] of [[fish, 'MAX'], [dish, '完美']]) {
    for (const value of [undefined, 0, 1, 2, 3.5, 5]) assert.equal(ratingBadge(item, value), undefined)
    assert.equal(ratingBadge({ ...item, max: 3 }, 3), undefined)
    assert.deepEqual(ratingBadge(item, 3), { label, next: 4 })
    assert.deepEqual(ratingBadge(item, 4), { label, next: 0 })
  }
  assert.equal(ratingBadge({ kind: 'achievements', max: 4 }, 3), undefined)
})

test('普通点星不能授予四星，徽章点击需核对三星状态，保存后重开可清除', async () => {
  for (const item of [fish, dish]) {
    const state = useJournal(() => {})
    assert.ok(await state.ready)
    assert.equal(await state.record(item, 4, 'badge'), false)
    assert.ok(await state.record(item, 3))
    assert.equal(await state.record(item, 4), false)
    assert.ok(await state.record(item, 4, 'badge'))
    const reopened = useJournal(() => {})
    assert.ok(await reopened.ready)
    assert.equal(reopened.marks.value[item.key], 4)
    assert.ok(await reopened.record(item, 0, 'badge'))
    assert.deepEqual(JSON.parse(raw).marks, {})
  }
  const badges = badgeEvents()
  assert.equal(badges.length, 12)
  for (const [index, action] of ['badge_max', 'badge_perfect'].entries()) {
    assert.deepEqual(badges.slice(index * 6, index * 6 + 6).map(x => x.action),
      [action, 'badge_stale', action, 'badge_saved', action, 'badge_saved'])
  }
  for (const [i, event] of badges.entries()) {
    assert.equal(event.runId, badges[i - i % 2].runId)
  }
})

test('排队期间状态变化或保存失败不会授予四星，日志区分过期和未保存', async () => {
  const state = useJournal(() => {})
  assert.ok(await state.ready)
  assert.ok(await state.record(dish, 3))
  const change = state.record(dish, 1)
  const click = state.record(dish, 4, 'badge')
  assert.ok(await change)
  assert.equal(await click, false)
  assert.equal(state.marks.value[dish.key], 1)
  assert.ok(await state.record(dish, 3))
  fail = true
  assert.equal(await state.record(dish, 4, 'badge'), false)
  assert.equal(state.marks.value[dish.key], 3)
  assert.equal(JSON.parse(raw).marks[dish.key], 3)
  assert.deepEqual(badgeEvents().map(x => x.action), ['badge_perfect', 'badge_stale', 'badge_perfect', 'badge_unsaved'])
})
