import test from 'node:test'
import assert from 'node:assert/strict'
import { readReminder, startReminder, duration } from '../src/fertilizer.ts'
import { createRecord } from '../src/records.ts'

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

test('发酵提醒重启沿用原期限，过期保留到确认，确认后只保留最近时长', async () => {
  let raw = null
  const reopen = async () => {
    const record = createRecord('test-reminder', readReminder, {
      async read() { return raw },
      async write(expected, data) { assert.equal(expected, raw); raw = data },
    }, () => ({ getItem: () => null, setItem() {} }))
    assert.ok(await record.ready)
    return record
  }
  const now = Date.now()
  const first = await reopen()
  await first.update(() => startReminder([10], 30, now))
  const restored = await reopen()
  assert.deepEqual(restored.read(), { deadline: now + 1800000, recent: [30, 10] })
  await restored.update(() => startReminder([30, 10], 1, now - 61000))
  const expired = await reopen()
  assert.equal(expired.read().deadline, now - 1000)
  await expired.update(current => ({ ...current, deadline: null }))
  assert.deepEqual((await reopen()).read(), { deadline: null, recent: [1, 30, 10] })
})
