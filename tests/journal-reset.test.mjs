import test from 'node:test'
import assert from 'node:assert/strict'
import { readDaily, addDaily } from '../src/daily.ts'

const profile = { uid: '0000123', nick: '测试', starCode: 'ABCDEFGH', reviewed: true, recognizedNick: '测试' }
const web = new Map([['xingjian.toolbox.shop.profile', JSON.stringify(profile)], ['xingjian.toolbox.theme', 'night']])
Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
  getItem: key => web.get(key) ?? null, setItem: (key, value) => web.set(key, value),
} })
const original = {
  marks: { 'creatures:41002': 4, 'cooking:2110024': 4, 'flowers:50194': 1 },
  fixed: ['creatures:41002'], recent: ['flowers:50194'],
}
const daily = addDaily(readDaily(null), '自定义')
daily.done = ['自定义']
const reminder = { deadline: Date.now() + 600000, recent: [10, 15] }
const files = new Map([['daily', JSON.stringify(daily)], ['reminder', JSON.stringify(reminder)]])
let fail, events = [], island = []
globalThis.isTauri = true
globalThis.window = { __TAURI_INTERNALS__: {
  async invoke(command, args) {
    if (command === 'journal_event') return events.push(args)
    if (command === 'island_creatures') return island.push(args.entries)
    if (command === 'read_record') return files.get(args.name) ?? null
    assert.equal(command, 'write_record')
    if (args.name === fail) throw Error('denied')
    assert.equal(files.get(args.name) ?? null, args.expected)
    files.set(args.name, args.data)
  },
} }
const { useJournal } = await import('../src/components/useJournal.ts')
const { dailyRecord, reminderRecord } = await import('../src/records.ts')
const { readLocalProfile } = await import('../src/shop-publish.ts')
const open = async () => {
  const state = useJournal(() => {})
  assert.ok(await state.ready)
  return state
}
const preview = state => state.prepareReset(() => true, async () => {})
test.beforeEach(() => {
  files.set('journal', JSON.stringify(original))
  fail = undefined
  events = []
  island = []
})

test('取消、确认期间编辑和损坏记录都不允许清空', async () => {
  const loading = useJournal(() => {})
  await assert.rejects(preview(loading).confirm(false), /变化/)
  assert.deepEqual(JSON.parse(files.get('journal')), original)
  const state = await open()
  const request = preview(state)
  request.cancel()
  await assert.rejects(request.confirm(true))
  assert.deepEqual(JSON.parse(files.get('journal')), original)
  const old = preview(state)
  await state.record({ kind: 'creatures', key: 'creatures:41003', max: 4, name: '虹鳟' }, 3)
  await assert.rejects(old.confirm(false), /变化/)
  assert.equal(state.marks.value['creatures:41003'], 3)
  files.set('journal', '{broken')
  const broken = useJournal(() => {})
  assert.equal(await broken.ready, false)
  await assert.rejects(preview(broken).confirm(true), /读取失败/)
  assert.equal(files.get('journal'), '{broken')
})

test('只重置图鉴可清焕彩和今日统计，保留固定、最近、每日、提醒、账号与偏好', async () => {
  const state = await open()
  await state.record({ kind: 'creatures', key: 'creatures:41003', max: 4, name: '虹鳟' }, 1)
  assert.deepEqual(island.at(-1), [])
  assert.ok(await state.restore({ ...state.marks.value, 'creatures:41003': 3 }, true, () => true, 'auto-unlock'))
  assert.equal(island.at(-1).length, 1)
  const recent = state.recent.value
  const request = preview(state)
  assert.equal(request.count, 4)
  await request.confirm(false)
  assert.deepEqual(state.marks.value, {})
  assert.deepEqual(island.at(-1), [])
  assert.deepEqual(JSON.parse(files.get('journal')), { marks: {}, fixed: original.fixed, recent })
  assert.deepEqual((await open()).marks.value, {})
  assert.deepEqual(dailyRecord.read(), daily)
  assert.deepEqual(reminderRecord.read(), reminder)
  assert.deepEqual(readLocalProfile(), profile)
  assert.equal(web.get('xingjian.toolbox.theme'), 'night')
  const resetActions = events.map(e => e.action).filter(action => !action.startsWith('account_'))
  assert.deepEqual(resetActions, ['preview', 'atlas', 'journal', 'saved'])
})

test('全部重置遇写入失败时恢复已改动的记录，不清账号或发出成功事件', async () => {
  for (fail of ['daily', 'reminder', 'journal']) {
    const state = await open()
    await assert.rejects(preview(state).confirm(true), /保留原记录/)
    assert.deepEqual(JSON.parse(files.get('journal')), original)
    assert.deepEqual(state.marks.value, original.marks)
    assert.deepEqual(dailyRecord.read(), daily)
    assert.deepEqual(reminderRecord.read(), reminder)
    assert.deepEqual(readLocalProfile(), profile)
    assert.ok(!state.resetting.value)
  }
  assert.equal(events.some(e => e.action === 'saved'), false)
})

test('取消提醒失败时恢复原倒计时，恢复失败时明确告警', async () => {
  for (const permanent of [false, true]) {
    const state = await open()
    const deadlines = []
    const request = state.prepareReset(() => true, async () => {
      deadlines.push(reminderRecord.read().deadline)
      if (permanent || deadlines.length === 1) throw Error('schedule')
    })
    await assert.rejects(request.confirm(true), permanent ? /部分记录未能恢复/ : /保留原记录/)
    assert.deepEqual(deadlines, [null, reminder.deadline])
    assert.deepEqual(dailyRecord.read(), daily)
    assert.deepEqual(reminderRecord.read(), reminder)
    assert.deepEqual(JSON.parse(files.get('journal')), original)
    assert.deepEqual(events.slice(-2).map(e => e.action), ['schedule_failed', permanent ? 'rollback_failed' : 'restored'])
  }
})

test('全部重置完成后每日恢复默认，提醒取消，保留账号及偏好，不记录用户内容', async () => {
  const state = await open()
  const sync = []
  const request = state.prepareReset(() => true, async () => { sync.push(reminderRecord.read()) })
  const first = request.confirm(true)
  await assert.rejects(preview(state).confirm(false), /其他操作/)
  await first
  assert.deepEqual(JSON.parse(files.get('journal')), { marks: {}, fixed: [], recent: [] })
  assert.deepEqual(dailyRecord.read(), readDaily(null))
  assert.deepEqual(sync, [{ deadline: null, recent: [] }])
  assert.deepEqual(readLocalProfile(), profile)
  assert.equal(web.get('xingjian.toolbox.theme'), 'night')
  assert.doesNotMatch(JSON.stringify(events), /自定义|0000123|测试|ABCDEFGH|creatures/)
})
