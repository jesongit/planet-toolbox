import assert from 'node:assert/strict'
import test from 'node:test'
import { checkUpdate, update } from '../src/updates.ts'

test('后台连接失败保持静默，手动检查反馈失败，两者均显示签名错误', async t => {
  let error
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async command => {
    assert.equal(command, 'check_update')
    if (error) throw error
    return { current: update.version, available: false }
  } } }
  t.after(() => { delete globalThis.window })
  for (error of ['更新连接失败', '无法初始化更新连接']) {
    update.status = ''
    await checkUpdate(true)
    assert.equal(update.status, '')
    assert.equal(update.checking, false)
    await checkUpdate()
    assert.equal(update.status, error)
  }
  error = undefined
  await checkUpdate()
  const checked = update.checked
  assert.ok(checked)
  error = '更新清单签名验证失败'
  for (const background of [true, false]) {
    update.status = ''
    await checkUpdate(background)
    assert.equal(update.status, error)
  }
  error = '更新连接失败'
  await checkUpdate(true)
  assert.equal(update.status, '更新清单签名验证失败')
  assert.equal(update.checked, checked)
})
