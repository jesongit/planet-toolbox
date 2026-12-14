import test from 'node:test'
import assert from 'node:assert/strict'
import { readDaily, addDaily, toggleDaily, removeDaily, dailyTasks, presets } from '../src/daily.ts'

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
test('每日展示选择独立于完成状态，换日只重置完成记录', () => {
  const initial = readDaily(null, six - 1)
  assert.equal(initial.visible.length, 6)
  assert.equal(presets.length, 18)
  assert.deepEqual(initial.visible, ['提升厨艺', '星锚购买', '友邻好感', '接星订单', '每日足迹', '街市每日'])
  const added = addDaily(initial, '  收拾仓库  ')
  const done = toggleDaily(added, '收拾仓库', false)
  const hidden = toggleDaily(done, '收拾仓库', true)
  assert.deepEqual(hidden.done, ['收拾仓库'])
  assert.equal(hidden.visible.length, 6)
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
  assert.deepEqual([...presets, ...state.custom].filter(name => state.visible.includes(name)), ['提升厨艺', '星锚购买', '友邻好感', '接星订单', '每日足迹', '街市每日', '整理仓库'])
  const changed = toggleDaily(state, '推进主线', true)
  assert.deepEqual(readDaily(JSON.stringify(changed), six), changed)
})
