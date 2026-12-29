import assert from 'node:assert/strict'
import test from 'node:test'
import { marketSchedule } from '../src/enhanced-schedule.ts'

function setup(t,retryDelay) {
  let now = 1000, scheduled, serial = 0
  const state = { same:true, busy:false, success:true, scans:0, interval:5000, probes:0, stable:0, reads:[] }
  const old = globalThis.window
  t.after(() => { globalThis.window = old })
  t.mock.method(Date, 'now', () => now)
  const start = (fn, delay) => {
    assert.ok(!scheduled, 'single timer')
    scheduled = { fn, delay, id: ++serial }
    return serial
  }
  globalThis.window = { setTimeout:start }
  t.mock.method(globalThis, 'clearTimeout', id => { if (scheduled?.id === id) scheduled = undefined })
  const watch = marketSchedule(async idle => { state.probes++; state.lastIdentityOnly=idle; return state.same },
    async reason => { state.reads.push(reason); return state.success },
    () => state.busy, () => state.stable++, () => state.interval, async () => { state.scans++ },
    undefined,retryDelay,()=>!!state.identityOnly)
  function advance(delay) {
    assert.equal(scheduled?.delay,delay)
    const {fn} = scheduled
    scheduled = undefined
    now += delay
    return fn()
  }
  return {watch,state,advance,idle:()=>!scheduled}
}

test('全部子项关闭只轻量核实玩家，五分钟后仍不读行情，身份变化才重新核实',async t=>{
  const {watch,state,advance,idle} = setup(t)
  watch.start(0)
  await advance(0)
  state.identityOnly=true
  for(let i=0;i<64;i++) await advance(5000)
  assert.equal(state.lastIdentityOnly,true)
  assert.equal(state.scans,0)
  assert.deepEqual(state.reads,['start'])
  state.same=false
  await advance(5000)
  assert.deepEqual(state.reads,['start','switch'])
  state.same=true
  state.identityOnly=false
  watch.start(0)
  await advance(0)
  await advance(5000)
  assert.equal(state.lastIdentityOnly,false)
  assert.equal(state.scans,1)
  watch.stop()
  assert.ok(idle())
})

test('开启立即读取，稳定世界复用同一轮探测与扫描，满五分钟复查，切换立即读取并重计时', async t => {
  const {watch,state,advance,idle} = setup(t)
  watch.start(500)
  await advance(500)
  for (let i=0;i<59;i++) await advance(5000)
  assert.deepEqual(state.reads,['start'])
  assert.equal(state.probes,59)
  assert.equal(state.scans,59)
  assert.equal(state.stable,1)
  await advance(5000)
  state.same=false
  await advance(5000)
  state.same=true
  await advance(5000)
  assert.deepEqual(state.reads,['start','timer','switch'])
  assert.equal(state.stable,2)
  watch.stop()
  assert.ok(idle())
})

test('过图未就绪逐步退避，成功恢复轻量检查，忙碌时暂停',async t=>{
  const {watch,state,advance} = setup(t)
  watch.start(500)
  state.busy=true
  await advance(500)
  assert.equal(state.reads.length,0)
  state.busy=false
  state.success=false
  await advance(5000)
  for(const delay of [5000,15000,30000,60000,90000]) await advance(delay)
  state.success=true
  await advance(90000)
  assert.equal(state.reads.length,7)
  assert.ok(state.reads.slice(1).every(r=>r==='retry'))
  await advance(5000)
  assert.equal(state.probes,1)
})

test('手动刷新和关闭会废弃仍在途的旧探测结果',async t=>{
  const {watch,state,advance,idle}=setup(t)
  watch.start(500)
  await advance(500)
  state.same=false
  const check=advance(5000)
  await watch.manual(async()=>true)
  await check
  const last=advance(5000)
  watch.stop()
  await last
  assert.deepEqual(state.reads,['start'])
  assert.ok(idle())
})

test('长周期窗口在整轮读失败时按短间隔重试，成功后恢复原周期，重新开启可提前重试',async t=>{
  const {watch,state,advance,idle}=setup(t,delay=>Math.min(delay,1000))
  state.interval=60000
  watch.start(0)
  await advance(0)
  state.same=false
  state.success=false
  await advance(60000)
  await advance(1000)
  state.success=true
  state.same=true
  watch.retime(true)
  await advance(0)
  await advance(60000)
  assert.deepEqual(state.reads,['start','switch','retry','retry'])
  assert.equal(state.scans,1)
  watch.stop()
  assert.ok(idle())
})


test('同一时钟按用户间隔调整，仍在五分钟准时刷新行情',async t=>{
  const {watch,state,advance}=setup(t)
  state.interval=121000
  watch.start(0)
  await advance(0)
  await advance(121000)
  await advance(121000)
  await advance(58000)
  assert.equal(state.scans,2)
  assert.deepEqual(state.reads,['start','timer'])
  watch.stop()
})

test('切换刷新频率保留原行情期限，在途读取不叠加定时器，关闭后不唤醒', async t=>{
  const {watch,state,advance,idle}=setup(t)
  watch.start(0)
  await advance(0)
  state.interval=500
  watch.retime(true)
  await advance(0)
  const underway=advance(500)
  state.interval=121000
  watch.retime()
  await underway
  await advance(121000)
  await advance(121000)
  await advance(57500)
  assert.deepEqual(state.reads,['start','timer'])
  assert.equal(state.scans,4)
  state.interval=5000
  watch.retime()
  await advance(5000)
  watch.stop()
  watch.retime(true)
  assert.ok(idle())
})
