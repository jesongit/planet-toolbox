import test from 'node:test'
import assert from 'node:assert/strict'
import { useCookingStatus } from '../src/cooking-status.ts'
import { useExperience, features } from '../src/experience.ts'

const idle = { ready: true, rounds: 1, confirmQuality: false, done: 0, phase: 'idle', message: '' }

test('运行阶段禁止修改轮数，重新打开工具页能读回失败原因，读取失败不显示过期状态', async () => {
  let result = { ...idle, phase: 'running', done: 1, message: '等待展示或领奖' }
  const calls = []
  const cooking = useCookingStatus(async name => {
    calls.push(name)
    if (!result) throw Error()
    return result
  })
  await cooking.refresh()
  assert.equal(cooking.state.value.message, '等待展示或领奖')
  assert.equal(cooking.busy.value, true)
  await cooking.configure({ rounds: 2, confirmQuality: true, continueOnIngredientChange: true })
  assert.deepEqual(calls, ['cooking_status'])
  result = { ...result, phase: 'finished', message: '单步等待超时，请检查游戏画面' }
  await cooking.refresh()
  assert.equal(cooking.busy.value, false)
  assert.equal(cooking.state.value.done, 1)
  assert.equal(cooking.state.value.message, result.message)
  result = null
  await cooking.refresh()
  assert.equal(cooking.state.value, undefined)
  assert.equal(cooking.busy.value, true)
  assert.match(cooking.warning.value, /重试/)
  result = idle
  await cooking.refresh()
  assert.equal(cooking.warning.value, '')
})

test('同一轮只读一次，晚到的查询不覆盖新设置，烹饪设置不写入自动跳过', async () => {
  const old = Promise.withResolvers(), calls = []
  const cooking = useCookingStatus(async (name, options) => {
    calls.push([name, options])
    return options ? { ...idle, ...options } : calls.length === 1 ? idle : old.promise
  })
  await cooking.refresh()
  const pending = cooking.refresh()
  await cooking.refresh()
  await cooking.configure({ rounds: 3, confirmQuality: true })
  old.resolve(idle)
  await pending
  assert.equal(cooking.state.value.rounds, 3)
  assert.deepEqual(calls, [['cooking_status', undefined], ['cooking_status', undefined],
    ['cooking_configure', { rounds: 3, confirmQuality: true, continueOnIngredientChange: false }]])
})

test('明确的跳过失败与其他提示独立，只读回不写入开关，关闭后按原生结果清除', async () => {
  const options = { gather: false, ...Object.fromEntries(features.map(([key]) => [key, key === 'skip'])) }
  const skipError = '输入被占用，未发送跳过操作'
  const calls = []
  const experience = useExperience(async (name, next) => {
    if (name === 'experience_configure') calls.push(next)
    const flags = next ?? options
    return { ...flags, message: '等待游戏前台', skipError: flags.skip ? skipError : null }
  })
  await experience.refresh()
  assert.equal(experience.state.value.skipError, skipError)
  await experience.toggle('dialogue')
  assert.equal(experience.state.value.skipError, skipError)
  assert.deepEqual(calls[0], { ...options, dialogue: true })
  await experience.toggle('skip')
  assert.equal(experience.state.value.skipError, null)
})

test('食材变化开关与轮数及高品质确认独立，切换页面保留，重开读回不限轮数和两个开关', async () => {
  let native = { ...idle, continueOnIngredientChange: false }
  const requests = []
  const open = () => useCookingStatus(async (name, options) => {
    if (name === 'cooking_configure') {
      requests.push(options)
      native = { ...native, ...options }
    }
    return native
  })
  const cooking = open()
  await cooking.refresh()
  assert.equal(cooking.state.value.continueOnIngredientChange, false)
  await cooking.configure({ continueOnIngredientChange: true })
  await cooking.refresh()
  await cooking.configure({ rounds: 0 })
  await cooking.configure({ confirmQuality: true })
  await cooking.configure({ continueOnIngredientChange: false })
  assert.deepEqual(requests, [
    { rounds: 1, confirmQuality: false, continueOnIngredientChange: true },
    { rounds: 0, confirmQuality: false, continueOnIngredientChange: true },
    { rounds: 0, confirmQuality: true, continueOnIngredientChange: true },
    { rounds: 0, confirmQuality: true, continueOnIngredientChange: false },
  ])
  await cooking.configure({ continueOnIngredientChange: true })
  native = { ...native, restored: true, settingsReady: true }
  const reopened = open()
  await reopened.refresh()
  assert.deepEqual(reopened.state.value, { ...idle, rounds: 0, confirmQuality: true,
    continueOnIngredientChange: true, restored: true, settingsReady: true })
  assert.equal(requests.length, 5)
})

test('旧版未返回食材开关或运行中拒绝修改时，以原生读回状态为准', async () => {
  let native = idle
  const cooking = useCookingStatus(async name => {
    if (name === 'cooking_configure' && native.phase === 'running') throw '烹饪中不能修改设置'
    return native
  })
  await cooking.refresh()
  assert.equal(cooking.state.value.continueOnIngredientChange, false)
  await cooking.configure({ continueOnIngredientChange: true })
  assert.equal(cooking.state.value.continueOnIngredientChange, false)
  native = { ...idle, phase: 'running', continueOnIngredientChange: false }
  await cooking.configure({ continueOnIngredientChange: true })
  assert.equal(cooking.state.value.continueOnIngredientChange, false)
  assert.equal(cooking.busy.value, true)
  assert.match(cooking.warning.value, /烹饪中/)
})

test('烹饪设置待恢复时不提交默认值，保存失败后显示实际状态并保留错误', async () => {
  const calls = []
  let native = { ...idle, settingsReady: false }
  const ui = useCookingStatus(async (name, options) => {
    if (options) {
      calls.push(options)
      native = { ...native, ...options, restored: false, persistenceError: '设置仅本次生效，无法保存' }
    }
    return native
  })
  await ui.refresh()
  assert.equal(ui.busy.value, true)
  await ui.configure({ rounds: 1 })
  native = { ...idle, settingsReady: true, restored: true, rounds: 0, confirmQuality: true, continueOnIngredientChange: true }
  await ui.refresh()
  assert.equal(ui.busy.value, false)
  await ui.configure({ confirmQuality: false })
  assert.deepEqual(calls, [{ rounds: 0, confirmQuality: false, continueOnIngredientChange: true }])
  await ui.refresh()
  assert.equal(ui.state.value.confirmQuality, false)
  assert.match(ui.state.value.persistenceError, /无法保存/)
})
