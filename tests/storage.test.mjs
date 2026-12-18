import assert from 'node:assert/strict'
import test from 'node:test'
import { checkIdleCache, formatBytes, storageRows, useStorage } from '../src/storage.ts'

test('网页缓存、代码缓存和独立游戏资源分别列出', () => {
  assert.deepEqual(storageRows.slice(0, 4).map(([key]) => key), ['cache', 'codeCache', 'planetData', 'planetImages'])
})

test('启动空闲检查遇到升级时跳过，每 24 小时最多尝试一次，失败保持静默', async () => {
  const calls = []
  const invoke = async (...args) => { calls.push(args); throw Error('WebView2 不可用') }
  const entries = new Map()
  const storage = { getItem: key => entries.get(key) ?? null, setItem: (key, value) => entries.set(key, value) }
  const start = Date.now(), day = 86_400_000
  await checkIdleCache(invoke, () => true, storage, start)
  assert.equal(entries.size, 0)
  await checkIdleCache(invoke, () => false, storage, start)
  await checkIdleCache(invoke, () => false, storage, start + day - 1)
  assert.deepEqual(calls, [['clear_disk_cache', { automatic: true }]])
  await checkIdleCache(invoke, () => false, storage, start + day)
  assert.equal(calls.length, 2)
  await checkIdleCache(invoke, () => false, { getItem() { throw Error('拒绝访问') } }, start + 2 * day)
  assert.equal(calls.length, 2)
})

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
