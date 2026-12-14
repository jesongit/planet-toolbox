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

test('下载完成后助手启动失败可重试，迟到的进度和后台检查不能覆盖错误，成功交接只由原生退出', async t => {
  const ui = await import('../src/updates.ts?install')
  const release = { available: true, current: '1.0.0', version: '1.0.1', size: 12, notes: '' }
  const handlers = [], installs = [], stopped = []
  const done = Promise.withResolvers(), started = Promise.withResolvers()
  globalThis.window = {
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: (_, id) => stopped.push(id) },
    __TAURI_INTERNALS__: {
      transformCallback: fn => handlers.push(fn),
      async invoke(cmd, args) {
        if (cmd === 'check_update') return release
        if (cmd === 'plugin:event|listen') return args.handler
        if (cmd === 'plugin:event|unlisten') return
        installs.push([cmd, args])
        if (installs.length === 1) {
          started.resolve()
          return done.promise
        }
        handlers[0]({ payload: { phase: 'downloading' } })
        assert.equal(ui.update.progress, null)
        handlers[1]({ payload: { phase: 'restarting' } })
      },
    },
  }
  t.after(() => { delete globalThis.window })
  await ui.checkUpdate()
  const pending = ui.installUpdate()
  await started.promise
  await ui.installUpdate()
  await ui.checkUpdate()
  assert.equal(ui.available.value, false)
  const emit = phase => handlers[0]({ payload: { phase, downloaded: 12, total: 12 } })
  emit('downloading')
  assert.equal(ui.update.progress.downloaded, 12)
  emit('verifying')
  assert.match(ui.update.status, /校验/)
  emit('preparing')
  assert.match(ui.update.status, /启动更新助手/)
  const reason = '程序路径已变化，请退出后重新打开工具箱再试。'
  done.reject(reason)
  await pending
  emit('downloading')
  assert.equal(ui.update.progress, null)
  assert.equal(ui.update.status, '')
  assert.equal(ui.available.value, true)
  await ui.checkUpdate(true)
  assert.equal(ui.update.installError, reason)
  await ui.installUpdate()
  assert.equal(ui.update.installError, '')
  assert.equal(ui.update.installing, true)
  assert.match(ui.update.status, /重启.*托盘/)
  assert.deepEqual(installs, Array(2).fill(['install_update', { version: '1.0.1' }]))
  assert.deepEqual(stopped, [1, 2])
})

test('进度监听不可用时仍执行安装并保留错误，手动复查后清除旧提示', async t => {
  const ui = await import('../src/updates.ts?missing-events')
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async cmd => {
    if (cmd === 'check_update') return { current: '1.0.1', available: true, version: '1.0.2' }
    assert.equal(cmd, 'install_update')
    throw Error('更新文件大小或 SHA-256 校验失败')
  } } }
  t.after(() => { delete globalThis.window })
  await ui.checkUpdate()
  await ui.installUpdate()
  assert.match(ui.update.installError, /SHA-256/)
  assert.equal(ui.update.installing, false)
  window.__TAURI_INTERNALS__.invoke = async () => { throw '更新清单签名验证失败' }
  await ui.checkUpdate()
  assert.equal(ui.update.installError, '')
  assert.equal(ui.update.release, null)
  assert.equal(ui.update.status, '更新清单签名验证失败')
})

test('启动握手等待手账读回，失败后即使重复调用也不能转成功', async t => {
  const calls = []
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async (name, args) => { calls.push([name, args]) } } }
  t.after(() => { delete globalThis.window })
  for (const result of [true, false, 'reject']) {
    const { confirmStartup } = await import(`../src/updates.ts?ready=${result}`)
    const ready = Promise.withResolvers()
    const pending = confirmStartup(ready.promise)
    await Promise.resolve()
    assert.deepEqual(calls, [])
    if (result === 'reject') ready.reject(Error('读回失败'))
    else ready.resolve(result)
    await pending
    await confirmStartup(Promise.resolve(true))
    assert.deepEqual(calls.splice(0), [['update_ready', result === true ? {} : { failed: true }]])
  }
})

test('启动确认返回后才允许查询恢复结果，握手异常仍可展示错误', async t => {
  t.after(() => { delete globalThis.window })
  for (const fail of [false, true]) {
    const { update, confirmStartup } = await import(`../src/updates.ts?handoff=${fail}`)
    const started = Promise.withResolvers(), result = Promise.withResolvers()
    globalThis.window = { __TAURI_INTERNALS__: { invoke: async () => {
      started.resolve()
      return result.promise
    } } }
    const pending = confirmStartup(Promise.resolve(true))
    await started.promise
    assert.equal(update.startupFinished, false)
    if (fail) result.reject(Error('offline'))
    else result.resolve(null)
    await pending
    assert.equal(update.startupFinished, true)
    assert.equal(!!update.recovery, fail)
  }
})
