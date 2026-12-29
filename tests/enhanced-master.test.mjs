import assert from 'node:assert/strict'
import test from 'node:test'
import { confirmMasterPlayer, masterEnabled, mayRestoreMaster, switchMaster } from '../src/enhanced-master.ts'

const uid = '001234567', other = '001234568'
const key = 'xingjian.toolbox.enhanced.master.v1.' + uid
const current = () => true
const apply = async enabled => enabled ? 3 : 4
const fail = () => { throw new Error('storage unavailable') }

function storage(t) {
  const before = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  const map = new Map()
  const store = {
    get length() { return map.size },
    key: index => [...map.keys()][index] ?? null,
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

test('启动保护读取共用和旧版偏好，不提前迁移或授权，共用关闭优先', t => {
  const store = storage(t)
  assert.equal(mayRestoreMaster(),false)
  store.setItem(key,'1')
  assert.equal(mayRestoreMaster(),true)
  assert.equal(store.getItem('xingjian.toolbox.enhanced.master.v2'),null)
  store.setItem('xingjian.toolbox.enhanced.master.v2','0')
  assert.equal(mayRestoreMaster(),false)
  store.setItem('xingjian.toolbox.enhanced.master.v2','1')
  assert.equal(mayRestoreMaster(),true)
})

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

test('总开关在本机共用，旧版只迁移已验证的凭据偏好，主动关闭覆盖旧值', async t => {
  const store = storage(t)
  store.setItem(key,'1')
  assert.equal(masterEnabled(other), false)
  assert.equal(masterEnabled(uid), true)
  assert.equal(masterEnabled(other), true)
  assert.deepEqual(await switchMaster('restore', other, current, async () => 7), {id:7, saved:true})
  assert.deepEqual(await switchMaster('disable', other, current, apply), {id:0, saved:true})
  assert.equal(masterEnabled(uid), false)
  assert.equal(masterEnabled(other), false)
})

test('本机确认开启后跨玩家、跨绑定恢复，不等待首帧，换号不改偏好', async t => {
  storage(t)
  const result = await switchMaster('enable', uid, current, async on => {
    assert.ok(on)
    assert.equal(masterEnabled(uid), false)
    return 3
  })
  assert.deepEqual(result, {id:3, saved:true})
  assert.equal(masterEnabled(uid), true)
  for (const player of [other,'001234569',uid]) {
    assert.doesNotThrow(() => confirmMasterPlayer(uid, player))
    assert.ok(masterEnabled(other))
  }
  await switchMaster('disable', uid, current, apply)
  assert.equal(masterEnabled(uid), false)
})

test('无有效设备凭据或缺失玩家身份不能操作，未核实玩家也可主动关闭', async t => {
  storage(t).setItem(key,'1')
  for (const player of ['', '000000000', 'not-uid', 123456789, undefined]) {
    assert.throws(() => confirmMasterPlayer(uid,player), e => e === 'profile')
  }
  assert.throws(() => confirmMasterPlayer('', uid), e => e === 'invalid_binding')
  await switchMaster('disable', uid, () => false, apply)
  assert.equal(masterEnabled(uid), false)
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
  assert.deepEqual(await switchMaster('enable', uid, current, run), {id:3,saved:false})
  assert.deepEqual(await switchMaster('disable', uid, current, run), {id:0, saved:false})
  assert.deepEqual(states, [true, false])
})
