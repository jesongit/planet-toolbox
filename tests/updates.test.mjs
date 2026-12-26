import assert from 'node:assert/strict'
import test from 'node:test'
import { setImmediate as settle } from 'node:timers/promises'
import { createRenderer, ref } from 'vue'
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

async function mountUpdates(t, { visible = true, storage = new Map(), check }) {
  const ui = await import(`../src/updates.ts?dialog=${t.name}`)
  const shown = ref(visible), commands = []
  globalThis.localStorage = { getItem: k => storage.get(k) ?? null, setItem: (k, v) => storage.set(k, v) }
  let timer
  globalThis.window = {
    setInterval(fn) { timer = fn; return 0 },
    __TAURI_INTERNALS__: { async invoke(command) {
      commands.push(command)
      if (command === 'check_update') return check()
      if (command !== 'update_ready') throw Error(command)
    } },
  }
  const renderer = createRenderer({ createComment: () => ({}), insert() {}, remove() {} })
  const app = renderer.createApp({ setup() {
    ui.useUpdates(true, Promise.resolve(true), shown)
    return () => null
  } })
  app.mount({})
  t.after(() => { app.unmount(); delete globalThis.window; delete globalThis.localStorage })
  await settle()
  return { ...ui, shown, commands, storage, timer }
}
const releaseOf = version => ({ current: '1.0.8', version, available: true, notes: '更新内容', size: 123 })

test('仅手动下载将 Github 置顶，节点连续编号，缺少来源时不虚构按钮', async t => {
  const ui = await import('../src/updates.ts?node-labels')
  const a = { id: 'a', github: false }, b = { id: 'b', github: false }
  const origin = { id: 'origin', github: true }
  const release = { ...releaseOf('1.0.9'), nodes: [a, b, origin] }
  const calls = []
  globalThis.window = { __TAURI_INTERNALS__: { async invoke(cmd, args) {
    if (cmd === 'check_update') return structuredClone(release)
    assert.equal(cmd, 'download_update')
    calls.push(args.node)
    throw '分发连接失败'
  } } }
  t.after(() => { delete globalThis.window })
  for (const [nodes, names, ids] of [
    [[a, b, origin], ['Github', '节点1', '节点2'], ['origin', 'a', 'b']],
    [[b, origin], ['Github', '节点1'], ['origin', 'b']],
    [[a, b], ['节点1', '节点2'], ['a', 'b']],
    [[origin], ['Github'], ['origin']],
    [[], [], []],
  ]) {
    release.nodes = nodes
    await ui.checkUpdate()
    assert.deepEqual(ui.downloadNodes.value.map(n => n.name), names)
    assert.deepEqual(ui.update.release.nodes.map(n => n.id), nodes.map(n => n.id))
    for (const { id, name } of ui.downloadNodes.value) {
      await ui.downloadUpdate(id)
      assert.equal(ui.update.downloadError, `${name} 下载失败，分发连接失败`)
    }
    assert.deepEqual(calls.splice(0), ids)
  }
})

test('手动下载只传所选节点和版本，允许同版，进度和重复操作与安装互斥', async t => {
  const ui = await import('../src/updates.ts?manual')
  const nodes = [{ id: 'a', github: false }, { id: 'b', github: true }]
  const calls = [], handlers = []
  const started = Promise.withResolvers(), result = Promise.withResolvers()
  globalThis.window = {
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} },
    __TAURI_INTERNALS__: {
      transformCallback: fn => handlers.push(fn),
      async invoke(cmd, args) {
        if (cmd === 'plugin:event|listen') return args.handler
        if (cmd === 'plugin:event|unlisten') return
        calls.push([cmd, args])
        if (cmd === 'check_update') return { ...releaseOf('1.0.8'), available: false, nodes }
        started.resolve()
        return result.promise
      },
    },
  }
  t.after(() => { delete globalThis.window })
  await ui.checkUpdate()
  await ui.downloadUpdate('https://example.org')
  const pending = ui.downloadUpdate('b')
  await started.promise
  assert.equal(ui.update.downloading, 'b')
  assert.equal(ui.update.installing, false)
  assert.equal(ui.updateBusy.value, true)
  handlers[0]({ payload: { phase: 'downloading', downloaded: 9, total: 123 } })
  assert.equal(ui.update.progress.downloaded, 9)
  await ui.downloadUpdate('a')
  await ui.checkUpdate(true, true)
  await ui.installUpdate()
  result.resolve('星笺工具箱-v1.0.8.exe')
  await pending
  handlers[0]({ payload: { phase: 'verifying' } })
  assert.match(ui.update.downloadMessage, /已保存.*星笺工具箱-v1\.0\.8\.exe/)
  assert.equal(ui.update.progress, null)
  assert.equal(ui.updateBusy.value, false)
  assert.deepEqual(calls.map(([cmd]) => cmd), ['check_update', 'download_update'])
  assert.deepEqual(calls[1][1], { version: '1.0.8', node: 'b' })
})

test('手动下载失败不切换节点，允许用户改选或再次检查，不丢失新版安装入口', async t => {
  const ui = await import('../src/updates.ts?manual-retry')
  const nodes = [{ id: 'one', github: false }, { id: 'two', github: false }]
  const seen = []
  globalThis.window = { __TAURI_INTERNALS__: { async invoke(cmd, args) {
    if (cmd === 'check_update') return { ...releaseOf('1.0.9'), nodes }
    assert.equal(cmd, 'download_update')
    seen.push(args.node)
    if (args.node === 'one') throw '更新文件大小或 SHA-256 校验失败'
    return '星笺工具箱-v1.0.9.exe'
  } } }
  t.after(() => { delete globalThis.window })
  await ui.checkUpdate()
  await ui.downloadUpdate('one')
  assert.deepEqual(seen, ['one'])
  assert.match(ui.update.downloadError, /节点1.*SHA-256/)
  assert.equal(ui.update.downloadMessage, '')
  assert.equal(ui.available.value, true)
  await ui.downloadUpdate('two')
  assert.deepEqual(seen, ['one', 'two'])
  assert.equal(ui.update.downloadError, '')
  assert.match(ui.update.downloadMessage, /已保存/)
  await ui.checkUpdate()
  assert.equal(ui.update.downloadMessage, '')
})

test('启动握手之后检查，收起时迟到的结果不弹，重新显示去重，关闭只暂缓且定时检查不弹', async t => {
  const first = Promise.withResolvers()
  let result = first.promise
  const m = await mountUpdates(t, { check: () => result })
  assert.deepEqual(m.commands, ['update_ready', 'check_update'])
  m.shown.value = false
  first.resolve(releaseOf('1.0.9'))
  await settle()
  assert.equal(m.promptedRelease.value, null)
  result = releaseOf('1.0.9')
  m.shown.value = true
  m.shown.value = false
  m.shown.value = true
  await settle()
  assert.equal(m.commands.length, 3)
  assert.equal(m.promptedRelease.value.version, '1.0.9')
  m.deferUpdate()
  m.timer()
  await settle()
  assert.equal(m.promptedRelease.value, null)
  assert.equal(m.storage.size, 0)
  m.shown.value = false
  m.shown.value = true
  await settle()
  assert.equal(m.promptedRelease.value.version, '1.0.9')
  m.skipUpdate()
  assert.equal(m.storage.get('xingjian.toolbox.update.skipped'), '1.0.9')
  assert.equal(m.promptedRelease.value, null)
  await m.checkUpdate()
  assert.equal(m.available.value, true)
  assert.equal(m.promptedRelease.value, null)
  assert.ok(!m.commands.includes('install_update'))
})

test('隐藏启动恢复跳过记录，低版、同版、无效版本不弹，更高版本按数字判断，写入失败允许暂缓', async t => {
  let version = '1.0.9'
  const storage = new Map([['xingjian.toolbox.update.skipped', '1.0.10']])
  const m = await mountUpdates(t, { visible: false, storage, check: () => releaseOf(version) })
  assert.equal(m.promptedRelease.value, null)
  for (version of ['1.0.8', '1.0.9', '1.0.10', 'bad', '1.0.11']) {
    m.shown.value = true
    await settle()
    if (version === '1.0.11') break
    assert.equal(m.promptedRelease.value, null)
    m.shown.value = false
  }
  assert.equal(m.promptedRelease.value.version, '1.0.11')
  localStorage.setItem = () => { throw Error('unavailable') }
  m.skipUpdate()
  assert.match(m.update.skipError, /无法保存/)
  assert.equal(m.update.skipped, '1.0.10')
  m.deferUpdate()
  assert.equal(m.promptedRelease.value, null)
})

test('关闭自动检查后重显和定时不请求，手动保留更新入口，重新开启仅提示高于当前的版本', async t => {
  let version = '1.0.10'
  const storage = new Map([['xingjian.toolbox.update.auto', 'false']])
  const m = await mountUpdates(t, { storage, check: () => releaseOf(version) })
  m.shown.value = false
  m.shown.value = true
  m.timer()
  assert.deepEqual(m.commands, ['update_ready'])
  await m.checkUpdate()
  assert.equal(m.available.value, true)
  assert.equal(m.promptedRelease.value, null)
  version = '1.0.8'
  m.toggleAutomatic()
  await settle()
  assert.equal(m.promptedRelease.value, null)
  version = '1.0.10'
  m.timer()
  m.shown.value = false
  m.shown.value = true
  await settle()
  assert.equal(m.promptedRelease.value.version, version)
  assert.equal(m.commands.length, 4)
})
