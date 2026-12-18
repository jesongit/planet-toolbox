import assert from 'node:assert/strict'
import test from 'node:test'
import { downloadDetails } from '../src/updates.ts'

test('下载进度使用真实 MiB 和图片数，总量未知不显示比例，剩余一个字节不报完成', () => {
  const mib = 1048576
  assert.deepEqual(downloadDetails(1.25 * mib, 2.5 * mib), { text: '1.25 MiB / 2.50 MiB', percentage: 50 })
  assert.deepEqual(downloadDetails(100, 2785, true), { text: '离线图片 100 / 2785', percentage: 3 })
  for (const total of [0, undefined, -1, NaN, 1]) {
    assert.deepEqual(downloadDetails(mib, total), { text: '1.00 MiB', percentage: null })
  }
  assert.equal(downloadDetails(0, mib).percentage, 0)
  assert.equal(downloadDetails(mib - 1, mib).percentage, 99)
  assert.equal(downloadDetails(mib, mib).percentage, 100)
})

function events(t, run) {
  const handlers = [], stopped = []
  globalThis.window = {
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: (event, id) => stopped.push([event, id]) },
    __TAURI_INTERNALS__: {
      transformCallback: fn => handlers.push(fn),
      async invoke(cmd, args) {
        if (cmd === 'plugin:event|listen') return args.handler
        if (cmd === 'plugin:event|unlisten') return
        return run(cmd, args)
      },
    },
  }
  t.after(() => { delete globalThis.window })
  return { stopped, emit: (index, phase, downloaded, total) => handlers[index]({ payload: { phase, downloaded, total } }) }
}

test('首次资料下载失败重试、回退源重新计数、同版检查与完成时均释放监听', async t => {
  const { planet, loadPlanetData, checkPlanetData } = await import('../src/planet-update.ts?progress')
  let attempt = 0
  const { emit, stopped } = events(t, (cmd, args) => {
    if (cmd !== 'planet_data' || !args.refresh) return null
    const i = attempt++
    assert.equal(planet.progress, null)
    assert.deepEqual(args, i === 2 ? { refresh: true, knownSequence: 7 } : { refresh: true })
    emit(i, 'checking', 0, 0)
    assert.equal(planet.progress, null)
    assert.match(planet.status, /版本信息/)
    if (i === 2) return { sequence: 7, files: {} }
    emit(i, 'indexing', 0, 0)
    assert.equal(planet.progress, null)
    assert.match(planet.status, /下载清单/)
    emit(i, 'downloading', 35, 100)
    assert.equal(planet.progress.downloaded, 35)
    assert.match(planet.status, /下载/)
    if (!i) throw Error('网络中断')
    emit(i, 'downloading', 0, 100)
    emit(0, 'verifying', 100, 100)
    assert.equal(planet.progress.downloaded, 0)
    emit(i, 'verifying', 100, 100)
    assert.match(planet.status, /校验/)
    return { sequence: 7 }
  })
  const convert = async () => { assert.equal(planet.progress, null) }
  await assert.rejects(loadPlanetData(convert), /网络中断/)
  assert.equal(planet.progress, null)
  await loadPlanetData(convert)
  assert.equal(planet.active, 7)
  await checkPlanetData(convert)
  emit(2, 'downloading', 1, 2)
  assert.equal(planet.progress, null)
  assert.match(planet.status, /最新版本/)
  assert.deepEqual(stopped, [1, 2, 3].map(id => ['planet-data-progress', id]))
})

test('更新弹窗安装时不能暂缓，收起再显示可查看进度，失败后恢复关闭', async t => {
  const ui = await import('../src/updates.ts?progress')
  const release = { available: true, current: '1.0.0', version: '1.0.1', size: 100, notes: '' }
  Object.assign(ui.update, { release, visible: true, startupFinished: true, promptVersion: release.version })
  const { emit, stopped } = events(t, cmd => {
    assert.equal(cmd, 'install_update')
    emit(0, 'downloading', 30, 100)
    ui.deferUpdate()
    assert.equal(ui.promptedRelease.value.version, release.version)
    ui.update.visible = false
    ui.deferUpdate()
    assert.equal(ui.promptedRelease.value, null)
    ui.update.visible = true
    assert.equal(ui.promptedRelease.value.version, release.version)
    assert.equal(ui.update.progress.downloaded, 30)
    emit(0, 'verifying', 100, 100)
    assert.match(ui.update.status, /校验/)
    emit(0, 'preparing', 100, 100)
    assert.match(ui.update.status, /助手/)
    throw Error('交接失败')
  })
  await ui.installUpdate()
  assert.equal(ui.update.installError, '交接失败')
  assert.equal(ui.update.progress, null)
  ui.deferUpdate()
  assert.equal(ui.promptedRelease.value, null)
  assert.deepEqual(stopped, [['update-progress', 1]])
})
