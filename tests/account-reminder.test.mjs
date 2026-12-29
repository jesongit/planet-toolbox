import test from 'node:test'
import assert from 'node:assert/strict'
import { effectScope, shallowRef } from 'vue'
import { createRecord } from '../src/records.ts'
import { readReminder } from '../src/fertilizer.ts'
import { useAccountReminder } from '../src/components/useAccountReminder.ts'

const flush = () => new Promise(resolve => setImmediate(resolve))
function account(uid, deadline = null, minutes = 10, beforeWrite = async () => {}) {
  let raw = JSON.stringify({deadline,recent:[minutes]})
  const reminder = createRecord('reminder', readReminder, {
    read: async () => raw,
    write: async (expected, data) => {
      await beforeWrite()
      assert.equal(expected,raw)
      raw = data
    },
  }, () => ({setItem(){}}))
  return { uid, reminder }
}
function setup(t, schedule = async () => {}) {
  const scope = effectScope()
  const active = shallowRef()
  const events = [], listeners = [], selected = [], messages = []
  const result = scope.run(() => useAccountReminder({
    account: () => active.value,
    resetting: () => false,
    schedule: async end => { events.push(end); await schedule(end) },
    listen: async confirm => {
      const entry = { confirm, stopped:false }
      listeners.push(entry)
      return () => { entry.stopped = true }
    },
    select: n => selected.push(n),
    notify: text => messages.push(text),
  }))
  t.after(() => scope.stop())
  return { ...result, active, events, listeners, selected, messages }
}

test('未绑定时不写提醒，切号即时撤回旧倒计时，历史时长和到期确认互不影响', async t => {
  const a = account('001',1000), b = account('002',1000,20)
  const ui = setup(t)
  await ui.change(15)
  assert.deepEqual(ui.events,[])
  ui.active.value = a
  await flush()
  assert.equal(ui.selected.at(-1),10)
  ui.active.value = undefined
  assert.equal(ui.state.value.deadline,null)
  assert.equal(ui.listeners[0].stopped,true)
  ui.active.value = b
  await flush()
  assert.deepEqual(ui.events,[1000,null,1000])
  assert.equal(ui.selected.at(-1),20)
  await ui.listeners[0].confirm(1000)
  await ui.listeners[1].confirm(1001)
  assert.equal(b.reminder.read().deadline,1000)
  await ui.listeners[1].confirm(1000)
  assert.equal(b.reminder.read().deadline,null)
  assert.equal(a.reminder.read().deadline,1000)
  ui.active.value = a
  await flush()
  assert.equal(ui.state.value.deadline,1000)
  ui.active.value = undefined
  await flush()
  assert.equal(ui.events.at(-1),null)
})

test('设置倒计时前发现换号，不改动旧账号的提醒或新增定时任务', async t => {
  const original=account('001',1000), ui=setup(t)
  original.verifyPlayer=async()=>{ui.active.value=undefined;return false}
  ui.active.value=original
  await flush()
  await ui.change(15)
  await flush()
  assert.deepEqual(original.reminder.read(),{deadline:1000,recent:[10]})
  assert.deepEqual(ui.events,[1000,null])
})

test('切换期间迟到的写入不能覆盖新账号的界面或原生倒计时', async t => {
  const gate = Promise.withResolvers()
  const a = account('001',null,10,()=>gate.promise), b = account('002',2000,20)
  const ui = setup(t)
  ui.active.value = a
  await flush()
  const change = ui.change(15)
  await flush()
  ui.active.value = b
  await flush()
  gate.resolve()
  await change
  assert.equal(ui.busy.value,false)
  assert.deepEqual(ui.events,[null,2000])
  assert.deepEqual(ui.state.value,{deadline:2000,recent:[20]})
  assert.deepEqual(a.reminder.read().recent,[15,10])
  assert.deepEqual(b.reminder.read().recent,[20])
})

test('上一账号的原生调用较慢时按序清除再恢复，不让旧回执重设计时器', async t => {
  const gate = Promise.withResolvers()
  const a = account('001',1000), b = account('002',2000)
  const ui = setup(t, end => end === 1000 ? gate.promise : Promise.resolve())
  ui.active.value = a
  await flush()
  ui.active.value = b
  await flush()
  assert.equal(ui.busy.value,true)
  assert.equal(ui.state.value.deadline,null)
  gate.resolve()
  await flush()
  assert.equal(ui.busy.value,false)
  assert.deepEqual(ui.events,[1000,null,2000])
  assert.equal(ui.state.value.deadline,2000)
})

test('调度失败仅回滚当前账号，重置清除及恢复回读同一份提醒', async t => {
  const a = account('001',1000), b = account('002',null,20)
  const ui = setup(t,async end=>{if(end > 2000) throw Error('unavailable')})
  ui.active.value = b
  await flush()
  await ui.change(30)
  assert.deepEqual(ui.state.value,{deadline:null,recent:[20]})
  assert.deepEqual(b.reminder.read(),ui.state.value)
  assert.match(ui.messages.at(-1),/已恢复/)
  ui.active.value = a
  await flush()
  const old = a.reminder.read()
  await a.reminder.update(()=>readReminder(null))
  await ui.syncReminder()
  assert.deepEqual(ui.state.value,readReminder(null))
  await a.reminder.update(()=>old)
  await ui.syncReminder()
  assert.deepEqual(ui.state.value,old)
  assert.deepEqual(ui.events.slice(-3),[1000,null,1000])
  assert.deepEqual(b.reminder.read(),{deadline:null,recent:[20]})
})
