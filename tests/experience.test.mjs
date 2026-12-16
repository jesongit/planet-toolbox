import assert from 'node:assert/strict'
import test from 'node:test'
import { readFileSync } from 'node:fs'
import { compile, h } from 'vue'
import { parse } from 'vue/compiler-sfc'
import { renderToString } from 'vue/server-renderer'
import { useExperience, features } from '../src/experience.ts'

const off = { reel: false, catching: false, vault: false, feeding: false, unlock: false, dialogue: false, shell: false, skip: false }
const initial = { ...off, message: '' }

test('体验优化只保留八个开关，自动砍树只展示快捷键，喂食间隔默认一秒', async () => {
  const source = readFileSync(new URL('../src/components/Experience.vue', import.meta.url), 'utf8')
  const { descriptor } = parse(source, { filename: 'Experience.vue' })
  const html = await renderToString(h({
    setup: () => ({ features, state: initial, ready: true, saving: false, hints: {}, draft: undefined, editInterval() {}, toggle() {}, changeInterval() {}, blurInterval() {} }),
    render: compile(descriptor.template.content),
  }))
  assert.equal(html.match(/role="switch"/g)?.length, 8)
  assert.match(html, /<input[^>]*aria-label="喂食间隔（秒）"[^>]*value="1"/)
  assert.match(html.replace(/<[^>]+>/g, ''), /自动砍树\s*Alt \+ F\s*开始\/停止/)
})

test('体验优化读取前保持关闭，读取时不发送配置，切换各项仅更新对应开关', async () => {
  const calls = []
  const ui = useExperience(async (name, options) => {
    calls.push([name, options])
    return { ...initial, ...options }
  })
  assert.deepEqual(ui.state.value, initial)
  assert.deepEqual(features.map(([, label]) => label), ['自动收杆', '自动捕抓', '自动越障', '自动喂食', '自动录入图鉴', '自动对话', '自动赶海', '自动跳过'])
  await ui.toggle('vault')
  await ui.refresh()
  await ui.toggle('reel')
  await ui.toggle('catching')
  await ui.toggle('vault')
  await ui.toggle('reel')
  assert.deepEqual(calls, [
    ['experience_status', undefined],
    ['experience_configure', { ...off, reel: true }],
    ['experience_configure', { ...off, reel: true, catching: true }],
    ['experience_configure', { ...off, reel: true, catching: true, vault: true }],
    ['experience_configure', { ...off, catching: true, vault: true }],
  ])
})

test('旧版六项状态默认关闭赶海，切换捕抓和赶海时互不影响且保留其余设置', async () => {
  const legacy = { reel: true, catching: true, vault: true, feeding: true, unlock: true, dialogue: true }
  const calls = []
  const ui = useExperience(async (name, options) => {
    if (name === 'experience_status') return { ...legacy, message: '请将星布谷地切到前台' }
    assert.equal(name, 'experience_configure')
    calls.push(options)
    return { ...options, message: '自动烹饪期间暂停' }
  })
  await ui.refresh()
  assert.equal(ui.state.value.shell, false)
  await ui.toggle('shell')
  await ui.toggle('catching')
  assert.equal(ui.state.value.shell, true)
  assert.equal(ui.state.value.message, '自动烹饪期间暂停')
  await ui.toggle('shell')
  assert.deepEqual(calls, [
    { ...legacy, shell: true, skip: false },
    { ...legacy, catching: false, shell: true, skip: false },
    { ...legacy, catching: false, shell: false, skip: false },
  ])
})

test('配置期间拒绝并发操作，晚到的旧查询不能覆盖服务端校正与提示', async () => {
  const read = Promise.withResolvers(), write = Promise.withResolvers()
  let calls = 0
  const ui = useExperience(async () => [initial, read.promise, write.promise][calls++])
  await ui.refresh()
  const pending = ui.refresh()
  const saving = ui.toggle('vault')
  assert.equal(ui.saving.value, true)
  await ui.toggle('reel')
  await ui.refresh()
  assert.equal(calls, 3)
  const actual = { ...initial, catching: true, message: '服务暂停' }
  write.resolve(actual)
  await saving
  read.resolve(initial)
  await pending
  assert.deepEqual(ui.state.value, actual)
  assert.equal(ui.saving.value, false)
})

test('设置失败后重新读取实际状态，即便旧查询还未返回也能恢复', async () => {
  const stale = Promise.withResolvers()
  let calls = 0
  const actual = { ...initial, reel: true }
  const ui = useExperience(async name => {
    if (name === 'experience_configure') throw '操作未确认'
    return [initial, stale.promise, actual][calls++]
  })
  await ui.refresh()
  const pending = ui.refresh()
  await ui.toggle('reel')
  stale.reject(Error('过期'))
  await pending
  assert.equal(ui.ready.value, true)
  assert.deepEqual(ui.state.value, actual)
  assert.equal(ui.warning.value, '操作未确认')
})

test('状态读取失败时保留上次显示并禁止覆盖，恢复连接后服从原生状态', async () => {
  let calls = 0
  const ui = useExperience(async () => {
    calls++
    if (calls === 2) throw Error('暂不可用')
    return { ...initial, reel: calls === 1 }
  })
  await ui.refresh()
  await ui.refresh()
  assert.equal(ui.ready.value, false)
  assert.equal(ui.state.value.reel, true)
  await ui.toggle('vault')
  assert.equal(calls, 2)
  await ui.refresh()
  assert.equal(ui.ready.value, true)
  assert.deepEqual(ui.state.value, initial)
  assert.equal(ui.warning.value, '')
})

test('自动对话可单独开启，与自动录入图鉴切换时保留其他开关', async () => {
  const enabled = { ...off, feeding: true, reel: true, vault: true, catching: true, unlock: true }
  const calls = []
  const ui = useExperience(async (name, options) => {
    if (name === 'experience_status') return { ...enabled, message: '等待游戏窗口' }
    assert.equal(name, 'experience_configure')
    calls.push(options)
    return { ...options, message: '' }
  })
  await ui.refresh()
  await ui.toggle('dialogue')
  await ui.toggle('unlock')
  await ui.toggle('dialogue')
  assert.deepEqual(calls, [
    { ...enabled, dialogue: true },
    { ...enabled, dialogue: true, unlock: false },
    { ...enabled, unlock: false },
  ])
})

test('自动录入图鉴可独立启停，保留原有四项设置，且不会触发手动截图', async () => {
  const calls = []
  const active = { ...off, reel: true, catching: true, vault: true, feeding: true }
  const ui = useExperience(async (name, options) => {
    if (name === 'experience_status') return { ...active, message: '' }
    assert.equal(name, 'experience_configure')
    calls.push(options)
    return { ...options, message: '' }
  })
  await ui.refresh()
  await ui.toggle('unlock')
  await ui.toggle('feeding')
  await ui.toggle('unlock')
  assert.deepEqual(calls, [
    { ...active, unlock: true },
    { ...active, unlock: true, feeding: false },
    { ...active, feeding: false },
  ])
})

test('缺粮提示和补充恢复只同步状态，保持喂食开启且不改变其他开关', async () => {
  const active = { ...off, feeding: true, reel: true, unlock: true }
  let message = ''
  const calls = []
  const ui = useExperience(async (name, options) => {
    calls.push([name, options])
    return { ...active, message }
  })
  await ui.refresh()
  message = '食物不足，补充后将自动喂食'
  await ui.refresh()
  assert.deepEqual(ui.state.value, { ...active, message })
  assert.equal(ui.ready.value, true)
  message = ''
  await ui.refresh()
  assert.deepEqual(ui.state.value, { ...active, message })
  assert.deepEqual(calls, Array(3).fill(['experience_status', undefined]))
})

test('喂食可单独启停，切换其他功能不丢失喂食状态，提交中不包含消息字段', async () => {
  const calls = []
  const ui = useExperience(async (name, options) => {
    if (name === 'experience_status') return { ...initial, vault: true, message: '等待游戏窗口' }
    calls.push(options)
    return { ...options, message: '' }
  })
  await ui.refresh()
  await ui.toggle('feeding')
  await ui.toggle('vault')
  await ui.toggle('feeding')
  assert.deepEqual(calls, [
    { ...off, vault: true, feeding: true },
    { ...off, feeding: true },
    off,
  ])
  assert.deepEqual(ui.state.value, initial)
})

test('旧版缺少自动跳过时按关闭处理，可独立启停，与对话、赶海和烹饪互不改写设置', async () => {
  const { skip: _, ...legacy } = initial
  const calls = []
  const ui = useExperience(async (name, options) => {
    if (name === 'experience_status') return legacy
    assert.equal(name, 'experience_configure')
    calls.push(options)
    return { ...options, message: options.skip ? '自动烹饪中，仅自动跳过生效' : '' }
  })
  await ui.refresh()
  assert.equal(ui.state.value.skip, false)
  await ui.toggle('skip')
  assert.equal(ui.state.value.skip, true)
  assert.match(ui.state.value.message, /自动跳过生效/)
  await ui.toggle('dialogue')
  await ui.toggle('shell')
  await ui.toggle('skip')
  assert.deepEqual(calls, [
    { ...off, skip: true },
    { ...off, skip: true, dialogue: true },
    { ...off, skip: true, dialogue: true, shell: true },
    { ...off, dialogue: true, shell: true },
  ])
  assert.equal(ui.state.value.skip, false)
})

test('初始化前禁止保存，重开读回全部八项，关闭失败提示来自原生且不混入下次提交', async () => {
  let native = { ...initial, settingsReady: false }
  const writes = []
  const open = () => useExperience(async (name, options) => {
    if (options) {
      writes.push(options)
      native = { ...native, ...options, restored: false, persistenceError: '本次已关闭，未能保存' }
    }
    return native
  })
  const ui = open()
  await ui.refresh()
  assert.equal(ui.ready.value, false)
  await ui.toggle('reel')
  const enabled = Object.fromEntries(features.map(([key]) => [key, true]))
  native = { ...initial, ...enabled, settingsReady: true, restored: true }
  await ui.refresh()
  assert.deepEqual(ui.state.value, native)
  assert.equal(ui.ready.value, true)
  await ui.toggle('skip')
  await ui.refresh()
  assert.deepEqual(writes, [{ ...enabled, skip: false }])
  assert.equal(ui.state.value.skip, false)
  assert.match(ui.state.value.persistenceError, /未能保存/)
  await ui.toggle('unlock')
  assert.deepEqual(writes[1], { ...enabled, skip: false, unlock: false })
  native = { ...initial, ...off, settingsReady: true, restored: true, persistenceError: null }
  const reopened = open()
  await reopened.refresh()
  assert.deepEqual(reopened.state.value, native)
  assert.equal(writes.length, 2)
})


test('喂食间隔以秒输入毫秒保存，修改开关保留间隔，非法输入不写入', async () => {
  const writes = []
  const ui = useExperience(async (name, options) => {
    if (options) writes.push(options)
    return { ...initial, feeding: true, ...options }
  })
  await ui.refresh()
  for (const sec of [0, .2, 61, NaN, Infinity]) await ui.setFeedSeconds(sec)
  assert.equal(writes.length, 0)
  await ui.setFeedSeconds(1.25)
  await ui.toggle('reel')
  assert.deepEqual(writes, [{ ...off, feeding:true, feedIntervalMs:1250 }, { ...off, feeding:true, reel:true, feedIntervalMs:1250 }])
  assert.equal(ui.state.value.feedIntervalMs, 1250)
})
