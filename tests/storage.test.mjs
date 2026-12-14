import assert from 'node:assert/strict'
import test from 'node:test'
import { formatBytes, useStorage } from '../src/storage.ts'

test('统计使用二进制单位，保留小文件与超大备份的大小', () => {
  assert.deepEqual([0, 125, 1024, 33554432, 2 ** 33].map(formatBytes),
    ['0 B', '125 B', '1.0 KiB', '32.0 MiB', '8.00 GiB'])
})

test('读取统计不清理，更新期间禁止清理，清理完成后才重新统计', async () => {
  const calls = []
  const clear = Promise.withResolvers()
  let updating = true
  const ui = useStorage(async (...args) => {
    calls.push(args)
    return args[0] === 'clear_disk_cache' ? clear.promise : { cache: calls.length === 1 ? 40 : 8 }
  }, () => updating)
  await ui.load()
  await ui.load(true)
  assert.deepEqual(calls, [['storage_usage']])
  updating = false
  const pending = ui.load(true)
  await ui.load(true)
  await ui.load()
  assert.equal(ui.busy.value, true)
  assert.equal(ui.message.value, '')
  assert.equal(ui.usage.value.cache, 40)
  assert.deepEqual(calls, [['storage_usage'], ['clear_disk_cache']])
  clear.resolve()
  await pending
  assert.equal(ui.usage.value.cache, 8)
  assert.match(ui.message.value, /已清理/)
  assert.equal(ui.busy.value, false)
})

test('原生清理拒绝时不显示成功，可继续刷新', async () => {
  const ui = useStorage(async command => {
    if (command === 'clear_disk_cache') throw '无法确认缓存目录安全'
    return { cache: 7, partial: true }
  }, () => false)
  await ui.load(true)
  assert.equal(ui.message.value, '')
  assert.match(ui.error.value, /安全/)
  await ui.load()
  assert.equal(ui.error.value, '')
  assert.equal(ui.usage.value.partial, true)
})
