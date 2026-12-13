import test from 'node:test'
import assert from 'node:assert/strict'
import { importMarks, mergeMarks } from '../src/backup.ts'

const local = { 'creatures:41001': 3, 'cooking:2110024': 2, 'achievements:local': 2, 'other:local': 1, 'future:id': 1 }
const incoming = { 'creatures:41001': 1 }
test('导入仅替换可分享的标记，预览清除和降星数量，不修改原数据', () => {
  assert.deepEqual(importMarks(local, incoming), {
    next: { ...incoming, 'achievements:local': 2, 'other:local': 1, 'future:id': 1 }, removed: 1, lowered: 1,
  })
  assert.equal(local['creatures:41001'], 3)
  assert.deepEqual(mergeMarks(local, incoming), local)
})
test('空手账和无匹配的手账不能清空本机图鉴', () => {
  assert.throws(() => importMarks(local, {}))
  assert.throws(() => importMarks(local, { 'unknown:id': 1 }))
})
