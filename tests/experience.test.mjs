import assert from 'node:assert/strict'
import test from 'node:test'
import { useExperience, features } from '../src/experience.ts'

const off = { reel: false, catching: false, vault: false, feeding: false, unlock: false, dialogue: false, shell: false, skip: false }
const initial = { ...off, message: '' }

test('体验优化默认全关，读取时不发送配置，切换各项仅更新对应开关', async () => {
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

test('自动跳过默认关闭，可独立启停，与对话、赶海和烹饪互不改写设置', async () => {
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
