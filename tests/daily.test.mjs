import test from 'node:test'
import assert from 'node:assert/strict'
import { readDaily, addDaily, toggleDaily, removeDaily, dailyTasks, moveDaily, presets } from '../src/daily.ts'

test('删除自定义与预设仅清除该项，重启和换日不回填，加号同名恢复预设原位', () => {
  const initial = addDaily(addDaily(readDaily(null, six), '整理仓库'), '散步')
  const before = { ...initial, done: ['整理仓库', '提升厨艺', '散步', '星锚购买'] }
  const hidden = toggleDaily(before, '提升厨艺', true)
  assert.deepEqual(hidden.done, before.done)
  const deleted = removeDaily(removeDaily(hidden, '提升厨艺'), '整理仓库')
  const keep = name => !['提升厨艺', '整理仓库'].includes(name)
  assert.deepEqual(dailyTasks(deleted), dailyTasks(before).filter(keep))
  assert.deepEqual(deleted.visible, before.visible.filter(keep))
  assert.deepEqual(deleted.done, ['散步', '星锚购买'])
  assert.deepEqual(removeDaily(deleted, '提升厨艺'), deleted)
  const raw = JSON.stringify(deleted)
  assert.deepEqual(readDaily(raw, six), deleted)
  assert.deepEqual(readDaily(raw, six + 86400000), { ...deleted, period: '2026-12-15', done: [] })
  const restored = addDaily(readDaily(raw, six), ' 提升厨艺 ')
  assert.deepEqual(dailyTasks(restored), ['散步', ...presets])
  assert.ok(restored.visible.includes('提升厨艺'))
  assert.deepEqual(restored.done, deleted.done)
  assert.throws(() => addDaily(restored, '提升厨艺'))
  assert.deepEqual(addDaily(restored, '整理仓库').custom, ['散步', '整理仓库'])
})

test('兼容旧版每日记录，移除名单损坏时拒绝写入，允许移除全部预设', () => {
  const state = readDaily(null, six)
  for (const removedPresets of [null, {}, [3], [' ']]) {
    assert.throws(() => readDaily(JSON.stringify({ ...state, removedPresets }), six))
  }
  const empty = presets.reduce(removeDaily, state)
  const persisted = readDaily(JSON.stringify({ ...empty, visible: state.visible, done: state.visible }), six)
  assert.deepEqual(dailyTasks(persisted), [])
  assert.deepEqual(persisted.visible, [])
  assert.deepEqual(persisted.done, [])
  assert.deepEqual(dailyTasks(addDaily(persisted, '提升厨艺')), ['提升厨艺'])
})

const six = Date.parse('2026-12-14T06:00:00+08:00')
const quiz = '万象馆知识问答'
test('旧版只补一次默认问答，已有同名自定义任务沿用原位、显隐和进度', () => {
  const old = { version: 2, period: '2026-12-14', visible: ['散步'], custom: ['散步'], done: ['散步'], removedPresets: ['提升厨艺'] }
  const upgraded = readDaily(JSON.stringify(old), six)
  assert.deepEqual(upgraded.visible, ['散步', quiz])
  assert.ok(!dailyTasks(upgraded).includes('提升厨艺'))
  for (const changed of [toggleDaily(upgraded, quiz, true), removeDaily(upgraded, quiz)]) {
    assert.deepEqual(readDaily(JSON.stringify(changed), six).visible, ['散步'])
  }
  const existing = readDaily(JSON.stringify({ ...old, custom: [quiz, '散步'], done: [quiz] }), six)
  assert.deepEqual(existing.custom, ['散步'])
  assert.deepEqual(existing.visible, ['散步'])
  assert.deepEqual(existing.done, [quiz])
  assert.equal(dailyTasks(existing)[0], quiz)
  assert.equal(dailyTasks(existing).filter(name => name === quiz).length, 1)
  for (const order of [null, {}, [''], [3]]) assert.throws(() => readDaily(JSON.stringify({ ...old, order }), six))
})

test('预设和自定义任务上下移动不改变勾选，重启、换日、恢复预设保留排序', () => {
  const initial = toggleDaily(addDaily(readDaily(null, six), '散步'), quiz, false)
  const up = moveDaily(initial, quiz, '散步')
  const down = moveDaily(up, '散步', '星锚购买')
  assert.deepEqual(dailyTasks(down).slice(0, 5), [quiz, '推进主线', '提升厨艺', '星锚购买', '散步'])
  assert.equal(dailyTasks(initial)[0], '散步')
  assert.deepEqual(down.visible, initial.visible)
  assert.deepEqual(down.done, [quiz])
  assert.deepEqual(readDaily(JSON.stringify(down), six), down)
  const tomorrow = readDaily(JSON.stringify(down), six + 86400000)
  assert.deepEqual(tomorrow.done, [])
  assert.deepEqual(dailyTasks(tomorrow), dailyTasks(down))
  assert.deepEqual(dailyTasks(addDaily(removeDaily(down, quiz), quiz)), dailyTasks(down))
  assert.equal(moveDaily(down, quiz, '不存在'), down)
  assert.ok(!removeDaily(down, '散步').order.includes('散步'))
})
test('每日展示选择独立于完成状态，换日只重置完成记录', () => {
  const initial = readDaily(null, six - 1)
  assert.equal(initial.visible.length, 7)
  assert.equal(presets.length, 19)
  assert.deepEqual(initial.visible, ['提升厨艺', '星锚购买', '友邻好感', '接星订单', '每日足迹', '街市每日', '万象馆知识问答'])
  const added = addDaily(initial, '  收拾仓库  ')
  const done = toggleDaily(added, '收拾仓库', false)
  const hidden = toggleDaily(done, '收拾仓库', true)
  assert.deepEqual(hidden.done, ['收拾仓库'])
  assert.equal(hidden.visible.length, 7)
  const restored = toggleDaily(hidden, '收拾仓库', true)
  assert.deepEqual(restored, done)
  const saved = JSON.stringify(restored)
  assert.deepEqual(readDaily(saved, six - 1), restored)
  assert.deepEqual(readDaily(saved, six), { ...restored, period: '2026-12-14', done: [] })
  assert.equal(toggleDaily(restored, '收拾仓库', false).done.length, 0)
})
test('每日拒绝空任务、重复任务和异常数据，允许隐藏所有任务', () => {
  let state = addDaily(readDaily(null), '自定义')
  for (const name of [' ', presets[1], ' 自定义 ', 'a'.repeat(41)]) assert.throws(() => addDaily(state, name))
  for (const task of state.visible) state = toggleDaily(state, task, true)
  assert.deepEqual(readDaily(JSON.stringify(state)).visible, [])
  assert.throws(() => readDaily('{}'))
})

test('旧清单使用新预设，保留自定义任务及其显隐和当天进度，重名只出现一次', () => {
  const old = { period: '2026-12-14', custom: ['整理仓库', '休息', '星锚购买'], visible: ['查看今日菜价', '整理仓库', '星锚购买'], done: ['整理仓库', '星锚购买', '查看今日菜价'] }
  const state = readDaily(JSON.stringify(old), six)
  assert.deepEqual(state.custom, ['整理仓库', '休息'])
  assert.deepEqual(state.done, ['整理仓库', '星锚购买'])
  assert.deepEqual([...presets, ...state.custom].filter(name => state.visible.includes(name)), ['提升厨艺', '星锚购买', '友邻好感', '接星订单', '每日足迹', '街市每日', '万象馆知识问答', '整理仓库'])
  const changed = toggleDaily(state, '推进主线', true)
  assert.deepEqual(readDaily(JSON.stringify(changed), six), changed)
})
