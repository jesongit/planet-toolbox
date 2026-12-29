import test from 'node:test'
import assert from 'node:assert/strict'
import { decodeBackup, encodeBackup } from '../offline/lib/journal-backup.ts'
import { uploadBackup, importMarks, mergeMarks, readMarks, shareCount } from '../src/backup.ts'
import { journalEntries } from '../src/catalog-core.ts'

const storage = new Map()
test.beforeEach(() => {
  storage.clear()
  const owner = JSON.stringify({ uid: '00123' })
  storage.set('xingjian.toolbox.shop.profile', owner)
  storage.set('xingjian.toolbox.journal.owner.v1', owner)
})
Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
  getItem: key => storage.get(key) ?? null,
  setItem: (key, value) => storage.set(key, value),
} })
const { readJournal, useJournal } = await import('../src/components/useJournal.ts')
const fish = { key: 'creatures:41001', name: '三色锦鲤', kind: 'creatures', max: 4 }
const radiant = { [fish.key]: 4, 'creatures:41002': 4 }
const local = { ...radiant, 'creatures:41003': 2, 'cooking:2110024': 4 }

test('本机焕彩按 4 保存，重开保留其他进度、固定和最近，非法等级仍拒绝', async () => {
  const original = { marks: { ...local, [fish.key]: 3 }, fixed: [fish.key], recent: ['cooking:2110024'] }
  storage.set(['xingjian', 'toolbox', 'journal', 'v1'].join('.'), JSON.stringify(original))
  const messages = []
  const state = useJournal(text => messages.push(text))
  assert.equal(await state.ready, true)
  const badgeClick = state.record(fish, 4, 'badge')
  const staleClick = state.record(fish, 1)
  assert.equal(await badgeClick, true)
  assert.equal(await staleClick, false)
  assert.deepEqual(messages, ['三色锦鲤 · 焕彩'])
  const reopened = useJournal(() => {})
  assert.equal(await reopened.ready, true)
  assert.deepEqual(reopened.marks.value, local)
  assert.deepEqual(reopened.fixed.value, original.fixed)
  assert.deepEqual(reopened.recent.value, [fish.key, ...original.recent])
  const scan = { ...local, [fish.key]: 1, 'creatures:41003': 4 }
  assert.equal(await reopened.restore(scan, true), false)
  assert.deepEqual(reopened.marks.value, local)
  assert.equal(await reopened.restore(scan, true, () => true, 'manual-capture'), true)
  assert.deepEqual(reopened.marks.value, { ...local, 'creatures:41003': 4 })
  for (const level of [5, 3.5, '4', -1]) {
    assert.throws(() => readJournal(JSON.stringify({ ...original, marks: { [fish.key]: level } })))
  }
})

test('自动焕彩仅可新增已确认键，重开保留且不能顺带授予其他生物焕彩', async () => {
  const state = useJournal(() => {})
  await state.ready
  const source = { radiantKey: fish.key }
  assert.equal(await state.restore(radiant, true, () => true, source), false)
  assert.deepEqual(state.marks.value, {})
  assert.ok(await state.restore({ [fish.key]: 4 }, true, () => true, source))
  const reopened = useJournal(() => {})
  await reopened.ready
  assert.deepEqual(reopened.marks.value, { [fish.key]: 4 })
})

test('仅手动录入显式清除的未解锁项可移除焕彩，取消保存和无关缺项保留原记录', async () => {
  const state = useJournal(() => {})
  await state.ready
  assert.ok(await state.restore(radiant, true, undefined, 'manual-capture'))
  assert.equal(await state.restore({}, true, () => false, 'manual-capture', [fish.key]), false)
  assert.deepEqual(state.marks.value, radiant)
  assert.ok(await state.restore({}, true, undefined, 'manual-capture', [fish.key]))
  const reopened = useJournal(() => {})
  await reopened.ready
  assert.deepEqual(reopened.marks.value, { 'creatures:41002': 4 })
})

test('UID 同步支持 v6 焕彩和菜肴四星，显式确认后可写入焕彩', async () => {
  let token
  await uploadBackup(local, { nick: '', starCode: '', uid: '00123' }, async (_, payload) => { token = payload.token; return '00123' })
  const web = await decodeBackup(token)
  assert.equal(web.version, 6)
  assert.deepEqual(web.creatureStars, { 41001: 4, 41002: 4, 41003: 2 })
  assert.equal(web.cookingStars['2110024'], 4)
  const { incoming } = await readMarks('00123', async () => token)
  assert.deepEqual(incoming, local)
  assert.deepEqual(importMarks(local, incoming), { next: local, removed: 0, lowered: 0 })
  assert.deepEqual(mergeMarks(local, incoming), local)
  assert.equal(local[fish.key], 4)
  const forged = await encodeBackup({ ...web, version: 5 })
  await assert.rejects(readMarks('00123', async () => forged), /无效/)
  assert.deepEqual(importMarks({}, radiant).next, radiant)
  assert.deepEqual(mergeMarks({ [fish.key]: 3 }, radiant), radiant)
  const state = useJournal(() => {})
  assert.equal(await state.ready, true)
  assert.equal(await state.restore(incoming, true), false)
  assert.equal(await state.restore(incoming, true, undefined, 'uid-sync'), true)
  assert.equal(await state.restore({ [fish.key]: 2 }, true, undefined, 'uid-sync'), true)
  assert.deepEqual(state.marks.value, radiant)
})

test('替换预览排除已有焕彩，缺项、低星、仅包含焕彩对应的三星时均保留本机焕彩', () => {
  const incoming = { [fish.key]: 1, 'creatures:41003': 1 }
  assert.deepEqual(importMarks(local, incoming), { next: { ...local, 'creatures:41003': 1 }, removed: 0, lowered: 1 })
  assert.deepEqual(importMarks(radiant, { [fish.key]: 3 }), { next: radiant, removed: 0, lowered: 0 })
  assert.deepEqual(mergeMarks(local, incoming), local)
})

test('作物、花卉和采集以仅合并模式导出，未涉及这些分组时保留原标记', async () => {
  const plants = Object.fromEntries(journalEntries().filter(x => ['crops', 'flowers', 'other'].includes(x.kind) && x.max === 1).map(x => [x.key, 1]))
  assert.ok(Object.keys(plants).length > 0)
  assert.equal(shareCount(plants), Object.keys(plants).length)
  await uploadBackup({ ...plants, ...radiant }, { nick: '', starCode: '', uid: '00123' }, async (_, { token }) => {
    const backup = await decodeBackup(token)
    assert.deepEqual(backup.mergeOnly, ['crop-variants', 'flowers', 'gathering'])
    assert.deepEqual(Object.keys(backup.collected), ['creatures', ...backup.mergeOnly])
    return '00123'
  })
  assert.deepEqual(importMarks(plants, { [fish.key]: 3 }).next, { ...plants, [fish.key]: 3 })
})
