import assert from 'node:assert/strict'
import test from 'node:test'
import { masterEnabled, switchMaster } from '../src/enhanced-master.ts'

const uid = '001234567', other = '001234568'
const key = 'xingjian.toolbox.enhanced.master.v1.' + uid
const current = () => true
const apply = async enabled => enabled ? 3 : 4
const fail = () => { throw new Error('storage unavailable') }

function storage(t) {
  const before = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  const map = new Map()
  const store = {
    getItem: k => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, v),
    removeItem: k => map.delete(k),
  }
  Object.defineProperty(globalThis, 'localStorage', { configurable:true, value:store })
  t.after(() => {
    if (before) Object.defineProperty(globalThis, 'localStorage', before)
    else delete globalThis.localStorage
  })
  return store
}

test('首次及旧版升级默认关闭，上传和追踪偏好不能代表用户同意开启', t => {
  const store = storage(t)
  store.setItem('xingjian.toolbox.enhanced.v1', '{"crops":true,"shop":true,"consignments":true}')
  assert.equal(masterEnabled(uid), false)
  for (const value of ['true', '0', 'broken']) {
    store.setItem(key, value)
    assert.throws(() => masterEnabled(uid), e => e === 'storage')
  }
  store.getItem = fail
  assert.equal(masterEnabled('000000000'), false)
  assert.throws(() => masterEnabled(uid), /storage unavailable/)
})

test('显式开启按 UID 保存，恢复时重新取得会话，主动关闭仅清除本账号选择', async t => {
  const store = storage(t)
  const result = await switchMaster('enable', uid, current, async on => {
    assert.ok(on)
    assert.equal(masterEnabled(uid), false)
    return 3
  })
  assert.deepEqual(result, {id:3, saved:true})
  assert.equal(masterEnabled(uid), true)
  assert.equal(masterEnabled(other), false)
  await switchMaster('enable', other, current, apply)
  store.setItem = fail
  assert.deepEqual(await switchMaster('restore', uid, current, async () => 7), {id:7, saved:true})
  assert.deepEqual(await switchMaster('disable', uid, current, apply), {id:0, saved:true})
  assert.equal(masterEnabled(uid), false)
  assert.equal(masterEnabled(other), true)
})

test('未绑定或开启失败不写入偏好，恢复失败保留原选择', async t => {
  storage(t)
  const invalid = e => e === 'invalid_binding'
  await assert.rejects(switchMaster('enable', uid, () => false, fail), invalid)
  await assert.rejects(switchMaster('enable', '', current, fail), invalid)
  await assert.rejects(switchMaster('enable', uid, current, async () => { throw 'busy' }), e => e === 'busy')
  assert.equal(masterEnabled(uid), false)
  await switchMaster('enable', uid, current, apply)
  await assert.rejects(switchMaster('restore', uid, () => false, fail), invalid)
  assert.equal(masterEnabled(uid), true)
})

test('开启期间换号或返回无效会话时立即停用，不保存开启', async t => {
  storage(t)
  for (const id of [3, 0]) {
    const states = []
    let valid = true
    await assert.rejects(switchMaster('enable', uid, () => valid, async on => {
      states.push(on)
      if (id) valid = false
      return id
    }), e => e === 'disabled')
    assert.deepEqual(states, [true, false])
    assert.equal(masterEnabled(uid), false)
  }
})

test('本机无法写入时仍可停用，主动关闭即使原生调用失败也先清除偏好', async t => {
  const store = storage(t)
  await switchMaster('enable', uid, current, apply)
  await assert.rejects(switchMaster('disable', uid, current, async () => { throw 'busy' }), e => e === 'busy')
  assert.equal(masterEnabled(uid), false)
  store.setItem = store.removeItem = fail
  const states = []
  const run = async on => { states.push(on); return apply(on) }
  assert.deepEqual(await switchMaster('enable', uid, current, run), {id:3, saved:false})
  assert.deepEqual(await switchMaster('disable', uid, current, run), {id:0, saved:false})
  assert.deepEqual(states, [true, false])
})
