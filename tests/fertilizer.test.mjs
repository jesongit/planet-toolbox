import test from 'node:test'
import assert from 'node:assert/strict'
import { readReminder, startReminder, duration } from '../src/fertilizer.ts'

test('最近四个时长去重置前，恢复时保留原到期时间', () => {
  const data = startReminder([20, 35, 62, 9], 62, 1000)
  assert.deepEqual(data, { deadline: 3721000, recent: [62, 20, 35, 9] })
  assert.deepEqual(readReminder(JSON.stringify(data)), data)
  assert.deepEqual(startReminder(data.recent, 1).recent, [1, 62, 20, 35])
  assert.equal(duration(62), '01:02')
  assert.equal(duration(5999), '99:59')
})
test('拒绝零时长、超范围和损坏的记录', () => {
  for (const n of [0, 1.5, 6000, -1]) assert.throws(() => startReminder([], n))
  for (const raw of ['{', '{}', '{"deadline":-1,"recent":[]}', '{"deadline":null,"recent":[0]}']) assert.throws(() => readReminder(raw))
})
