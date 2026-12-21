import test from 'node:test'
import assert from 'node:assert/strict'
import { confirmStartup, update } from '../src/updates.ts'

const snapshot = sequence => ({ sequence, schemaVersion: '1.2.0', files: {} })
function native(t, invoke) {
  globalThis.window = { __TAURI_INTERNALS__: { invoke } }
  t.after(() => { delete globalThis.window })
}

test('首次下载前确认升级，断网可重试，完整手账就绪后只恢复一次工具', async t => {
  const { loadPlanetData, planet } = await import('../src/planet-update.ts?first')
  const calls = []
  let offline = true
  native(t, async (cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'read_record') return args.name === 'journal' ? '{}' : null
    if (cmd === 'planet_data' && args.refresh) {
      if (offline) throw '连接失败'
      return snapshot(6)
    }
    return null
  })
  const convert = async (s, activate) => { calls.push(['convert', s.sequence, activate]) }
  await assert.rejects(loadPlanetData(convert), e => e === '连接失败')
  assert.equal(planet.error, '连接失败')
  assert.equal(planet.active, 0)
  assert.equal(planet.busy, false)
  assert.equal(update.startupFinished, false)
  assert.deepEqual(calls.filter(([cmd]) => cmd !== 'read_record'), [
    ['planet_data', { refresh: false }], ['update_ready', { deferTools: true }], ['planet_data', { refresh: true }],
  ])
  offline = false
  assert.equal(await loadPlanetData(convert), false)
  assert.equal(planet.active, 6)
  assert.equal(planet.error, '')
  assert.deepEqual(calls.slice(-2), [['convert', 6, true], ['planet_accept', { sequence: 6 }]])
  await confirmStartup(Promise.resolve(true))
  await confirmStartup(Promise.resolve(true))
  assert.equal(update.startupFinished, true)
  assert.deepEqual(calls.filter(([cmd]) => cmd === 'update_ready' || cmd === 'planet_tools_ready'), [
    ['update_ready', { deferTools: true }], ['planet_tools_ready', {}],
  ])
  assert.ok(!calls.some(([cmd]) => cmd === 'write_record'))
})

test('缓存直接启动，后台串行核对新资料，不热切换也不重复接受', async t => {
  const { loadPlanetData, checkPlanetData, planet } = await import('../src/planet-update.ts?cached')
  const calls = []
  let remote = 7
  native(t, async (cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'planet_data') return snapshot(args.refresh ? remote : 6)
  })
  const convert = async (s, activate) => {
    calls.push(['convert', s.sequence, activate])
    if (s.sequence === 8) throw Error('关联异常')
  }
  assert.equal(await loadPlanetData(convert), true)
  assert.deepEqual(calls, [['planet_data', { refresh: false }], ['convert', 6, true]])
  await Promise.all([checkPlanetData(convert), checkPlanetData(convert)])
  assert.deepEqual(calls.slice(2), [['planet_data', { refresh: true, knownSequence: 6 }], ['convert', 7, false], ['planet_accept', { sequence: 7 }]])
  await checkPlanetData(convert)
  assert.deepEqual(calls.at(-1), ['planet_data', { refresh: true, knownSequence: 7 }])
  remote = 8
  await checkPlanetData(convert)
  assert.equal(planet.error, '关联异常')
  remote = 6
  await checkPlanetData(convert)
  assert.match(planet.error, /低于/)
  assert.equal(planet.active, 6)
  assert.equal(planet.pending, 7)
  assert.equal(calls.filter(([cmd]) => cmd === 'planet_accept').length, 1)
})

test('资料结构不兼容时只提示升级工具箱并保留当前资料', async t => {
  const { checkPlanetData, planet } = await import('../src/planet-update.ts?upgrade-required')
  native(t, async cmd => cmd === 'planet_data' ? snapshot(8) : null)
  planet.active = 6
  planet.pending = 7
  await checkPlanetData(async () => { throw Error('data_schema_incompatible:1.3.0:资料结构 1.3.0 不兼容，请更新工具箱') })
  assert.equal(planet.active, 6)
  assert.equal(planet.pending, 7)
  assert.equal(planet.upgradeRequired, true)
  assert.equal(planet.error, '游戏资料结构已更新，请升级工具箱后再重试。')
})

test('无缓存时拒绝损坏记录，预检失败或完整手账读取失败均不恢复辅助', async t => {
  let record
  const calls = []
  native(t, async (cmd, args) => {
    if (cmd === 'read_record') return record
    calls.push([cmd, args])
    return null
  })
  for (record of ['{', 'null', '[]', '1', 'false', '"text"', '{}']) {
    const ui = await import(`../src/updates.ts?record=${encodeURIComponent(record)}`)
    await ui.confirmDataShell()
    await ui.confirmStartup(Promise.resolve(false))
    await ui.confirmStartup(Promise.resolve(true))
    assert.deepEqual(calls.splice(0), [['update_ready', record === '{}' ? { deferTools: true } : { failed: true }]])
    assert.ok(ui.update.recovery)
  }
})

test('首次资料保存失败不进入主界面，重试成功才标记资料可用', async t => {
  const { loadPlanetData, planet } = await import('../src/planet-update.ts?save')
  let attempts = 0
  native(t, async (cmd, args) => {
    if (cmd === 'planet_data' && args.refresh) return snapshot(9)
    if (cmd === 'planet_accept' && !attempts++) throw '磁盘空间不足'
    return null
  })
  const convert = async () => {}
  await assert.rejects(loadPlanetData(convert), e => e === '磁盘空间不足')
  assert.equal(planet.active, 0)
  assert.equal(planet.error, '磁盘空间不足')
  assert.equal(await loadPlanetData(convert), false)
  assert.equal(planet.active, 9)
  assert.equal(planet.error, '')
})

test('本地记录不可用时同版修复也要取完整快照，后台检查才复用版本号', async t => {
  const { loadPlanetData, planet } = await import('../src/planet-update.ts?repair')
  let requests = 0, converted = 0
  native(t, async (cmd, args) => {
    if (cmd !== 'planet_data') return null
    if (!args.refresh) return null
    requests++
    assert.deepEqual(args, { refresh: true })
    return snapshot(6)
  })
  planet.active = 6
  assert.equal(await loadPlanetData(async s => { converted++; assert.equal(s.sequence, 6) }), false)
  assert.equal(requests, 1)
  assert.equal(converted, 1)
})

test('静态预取只添加主界面模块的 modulepreload，不执行应用或预取可选面板', async () => {
  const { default: config } = await import('../vite.config.ts')
  const plugin = config.plugins.find(p => p.name === 'check-startup-dependencies')
  const chunk = (fileName, facadeModuleId) => ({ type: 'chunk', isDynamicEntry: true, facadeModuleId, fileName })
  const bundle = { settings: chunk('assets/settings.js', '/src/components/Settings.vue') }
  assert.equal(plugin.transformIndexHtml('', { bundle }), undefined)
  bundle.app = chunk('assets/app-123.js', 'D:\\code\\src\\App.vue')
  assert.deepEqual(plugin.transformIndexHtml('', { bundle }), [
    { tag: 'link', attrs: { rel: 'modulepreload', crossorigin: '', href: '/assets/app-123.js' } },
  ])
})
