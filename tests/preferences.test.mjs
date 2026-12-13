import test from 'node:test'
import assert from 'node:assert/strict'
import { parsePreferences } from '../src/preferences.ts'

test('偏好保留有效值，丢失或损坏时回到原有默认行为', () => {
  const defaults = { startup: 'all', showRecent: true, minutes: 5 }
  for (const raw of [null, 'null', '{', '{"startup":"xx","minutes":-1,"compact":"false"}']) {
    assert.deepEqual(parsePreferences(raw), defaults)
  }
  const legacy = { startup: 'life', showRecent: false, compact: true, minutes: 10 }
  assert.deepEqual(parsePreferences(JSON.stringify(legacy)), { startup: 'life', showRecent: false, minutes: 10 })
  const saved = { startup: 'life', showRecent: false, minutes: 10 }
  assert.deepEqual(parsePreferences(JSON.stringify({ ...saved, density: 'compact', floating: true })), saved)
})
