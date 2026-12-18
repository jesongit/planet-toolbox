import test from 'node:test'
import assert from 'node:assert/strict'
import { setImmediate as settle } from 'node:timers/promises'
import { createRenderer, ref } from 'vue'
import { savedSettingsValid } from '../src/preferences.ts'
import { waitForSettings } from '../src/updates.ts'

test('清理授权等待两项已有读取，独立于重新置顶写入，超时或异常即保留', async () => {
  for (const first of [0, 1]) {
    const reads = [Promise.withResolvers(), Promise.withResolvers()]
    const write = Promise.withResolvers()
    const restoring = reads[1].promise.then(() => write.promise)
    let result
    const waiting = waitForSettings(reads.map(r => r.promise)).then(value => { result = value })
    reads[first].resolve(true)
    await settle()
    assert.equal(result, undefined)
    reads[1 - first].resolve(true)
    await waiting
    assert.equal(result, true)
    write.resolve()
    await restoring
  }
  const late = Promise.withResolvers()
  const expired = waitForSettings([late.promise, Promise.resolve(true)], 5)
  assert.equal(await expired, false)
  late.resolve(true)
  assert.equal(await expired, false)
  assert.equal(await waitForSettings([Promise.resolve(false), Promise.resolve(true)]), false)
  assert.equal(await waitForSettings([Promise.resolve(true), Promise.reject(Error('读失败'))]), false)
  assert.equal(await waitForSettings([]), false)
})

test('备份清理前核对原始设置，允许首次使用和旧版字段，损坏或访问失败均保留', t => {
  const values = new Map()
  globalThis.localStorage = { getItem: key => values.get(key) ?? null }
  t.after(() => { delete globalThis.localStorage })
  assert.equal(savedSettingsValid(), true)
  const set = (name, value) => values.set('xingjian.toolbox.' + name, value)
  for (const [key, good, bad] of [
    ['theme', 'night', 'broken'], ['opacity', '78', '0'], ['island', 'true', '1'], ['pinned', 'false', ''],
    ['preferences.v1', '{"minutes":10,"compact":true}', '{"minutes":1}'],
    ['preferences.v1', '{"showRecent":false}', '{"showRecent":1}'],
    ['shop.buy', '{"count":0,"meat":true,"egg":false,"milk":true}', '{"count":0}'],
    ['shop.profile', '{"nick":"虚拟","uid":""}', '{"uid":0}'],
  ]) {
    set(key, bad)
    assert.equal(savedSettingsValid(), false, key)
    set(key, good)
    assert.equal(savedSettingsValid(), true, key)
  }
  for (const raw of ['{', 'null', '[]', '42']) {
    set('preferences.v1', raw)
    assert.equal(savedSettingsValid(), false)
  }
  localStorage.getItem = () => { throw Error('不可访问') }
  assert.equal(savedSettingsValid(), false)
})

test('完整启动才授权清理，资料页仅签收升级，读取异常不改变原握手与辅助恢复', async t => {
  const calls = []
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async (cmd, args) => { calls.push([cmd, args]); return null } } }
  t.after(() => { delete globalThis.window })
  for (const deferred of [false, true]) {
    for (const mode of ['ok', 'records', 'preferences', 'exception', 'fallback', 'recovery']) {
      const ui = await import(`../src/updates.ts?cleanup=${deferred}-${mode}`)
      if (deferred) {
        await ui.confirmStartup(Promise.resolve(true), undefined, true, () => true)
        assert.deepEqual(calls.splice(0), [['update_ready', { deferTools: true }]])
      }
      if (mode === 'fallback') ui.preserveBackups()
      if (mode === 'recovery') ui.update.recovery = '待恢复'
      await ui.confirmStartup(Promise.resolve(mode !== 'records'), undefined, false, () => {
        if (mode === 'exception') throw Error('偏好不可用')
        return mode !== 'preferences'
      })
      await ui.confirmStartup(Promise.resolve(true), undefined, false, () => true)
      const expected = mode === 'ok' ? { allowCleanup: true } : mode === 'records' ? { failed: true } : {}
      assert.deepEqual(calls.splice(0), deferred && mode === 'records' ? [] : [
        [deferred ? 'planet_tools_ready' : 'update_ready', expected],
      ], `${mode} deferred=${deferred}`)
      assert.equal(ui.update.startupFinished, true)
    }
  }
})

test('读取自动更新设置失败时使用默认值并完成启动，但不清理历史备份', async t => {
  t.after(() => { delete globalThis.window; delete globalThis.localStorage })
  const renderer = createRenderer({ createComment: () => ({}), insert() {}, remove() {} })
  for (const mode of ['valid', 'auto', 'skipped', 'error']) {
    const ui = await import(`../src/updates.ts?cleanup-pref=${mode}`)
    const calls = []
    globalThis.window = { setInterval() { return 0 }, __TAURI_INTERNALS__: { invoke: async (cmd, args) => {
      if (cmd === 'update_ready') calls.push(args)
      return null
    } } }
    globalThis.localStorage = { getItem(key) {
      if (mode === 'error') throw Error('存储异常')
      return key.endsWith('.' + mode) ? 'bad' : null
    } }
    const app = renderer.createApp({ setup() {
      ui.useUpdates(true, Promise.resolve(true), ref(false), () => true)
      return () => null
    } })
    app.mount({})
    await settle()
    app.unmount()
    assert.deepEqual(calls, [mode === 'valid' ? { allowCleanup: true } : {}])
    assert.equal(ui.update.startupFinished, true)
  }
})
