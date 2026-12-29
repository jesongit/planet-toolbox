import assert from 'node:assert/strict'
import test from 'node:test'
import { effectScope, nextTick, proxyRefs, shallowReactive } from 'vue'
import { useTrackingAccess } from '../src/components/useTrackingAccess.ts'

const day = 86400000
const grant = (refreshInMs = day, expiresInMs = null) => ({allowed:true,refreshInMs,expiresInMs})
const denied = {allowed:false,refreshInMs:day,expiresInMs:null}
async function setup(t, ...responses) {
  const calls = [], events = [], messages = []
  globalThis.isTauri = true
  globalThis.window = Object.assign(new EventTarget(), {__TAURI_INTERNALS__: {
    invoke:async (command,args) => {assert.equal(command,'journal_event');events.push(args)},
  }})
  globalThis.document = new EventTarget()
  t.mock.timers.enable({apis:['Date','setTimeout'],now:Date.parse('2026-12-19T05:59:50+08:00')})
  let monotonic=0
  t.mock.method(performance,'now',()=>monotonic)
  const scope = effectScope()
  const state = shallowReactive({uid:'001234567',offline:false,granted:0,revoked:0})
  const access=scope.run(()=>proxyRefs(useTrackingAccess({
    account:()=>state.uid, offline:()=>state.offline,
    request:async uid=>{
      calls.push(uid)
      const reply=responses.shift()
      if(typeof reply==='string') throw reply
      return reply
    },
    invalid:e=>{ if(e!=='invalid_binding')return false;state.uid='';return true },
    granted:()=>state.granted++, revoked:()=>state.revoked++,
    show:(_,feature,message)=>messages.push({feature,message}),
  })))
  t.after(()=>{
    scope.stop()
    delete globalThis.window
    delete globalThis.document
    delete globalThis.isTauri
  })
  const flush=async()=>{await nextTick();await nextTick()}
  const advance=async ms=>{monotonic+=ms;t.mock.timers.tick(ms);await flush()}
  await flush()
  return {access,scope,state,calls,events,messages,advance,flush}
}

test('启动检查一次，准点复查，普通绑定续租、窗口唤起和联网不重复请求',async t=>{
  const {access,state,calls,events,advance,flush}=await setup(t,grant(10000),grant(),denied)
  assert.equal(access.allowed,true)
  await advance(9999)
  window.dispatchEvent(new Event('focus'))
  assert.equal(calls.length,1)
  await advance(1)
  assert.equal(calls.length,2)
  assert.equal(access.allowed,true)
  assert.equal(state.granted,1)
  state.offline=true
  await flush()
  state.offline=false
  await flush()
  window.dispatchEvent(new Event('online'))
  await advance(day-1)
  assert.equal(calls.length,2)
  await advance(1)
  assert.equal(calls.length,3)
  assert.equal(access.allowed,false)
  assert.equal(state.revoked,1)
  assert.deepEqual(events.map(e=>e.action),['enhanced_grant_start','enhanced_grant_allowed',
    'enhanced_grant_daily','enhanced_grant_allowed','enhanced_grant_daily','enhanced_grant_denied'])
  assert.equal(JSON.stringify(events).includes(state.uid),false)
})

test('启动时无权，每次手动开启立即复查，随后按 Bot 返回的 06:00 继续复查',async t=>{
  const {access,state,calls,events,messages,advance}=await setup(t,denied,grant(10000),grant(8000),denied,grant())
  assert.equal(access.current(),false)
  await access.checkOnEnable()
  assert.equal(access.current(),true)
  assert.equal(state.granted,1)
  assert.match(messages[0].message,/获得生物追踪授权/)
  await advance(2000)
  await access.checkOnEnable()
  assert.equal(calls.length,3)
  assert.equal(state.granted,1)
  assert.equal(messages.length,1)
  await advance(7999)
  assert.equal(access.current(),true)
  await advance(1)
  assert.equal(access.current(),false)
  assert.equal(state.revoked,1)
  await access.checkOnEnable()
  assert.equal(access.current(),true)
  assert.equal(calls.length,5)
  assert.deepEqual(events.map(e=>e.action),['enhanced_grant_start','enhanced_grant_denied',
    'enhanced_grant_enable','enhanced_grant_allowed','enhanced_grant_enable','enhanced_grant_allowed',
    'enhanced_grant_daily','enhanced_grant_denied','enhanced_grant_enable','enhanced_grant_allowed'])
  assert.equal(JSON.stringify(events).includes(state.uid),false)
})

test('重新开启期间旧权限立即失效，网络错误后可主动复查，撤权不影响绑定',async t=>{
  const reply=Promise.withResolvers()
  const {access,state,messages,advance,calls}=await setup(t,grant(),reply.promise,grant(),denied)
  const checking=access.checkOnEnable()
  assert.equal(access.current(),false)
  reply.reject('network')
  await checking
  assert.equal(access.current(),false)
  assert.match(messages[0].message,/暂停/)
  await access.checkOnEnable()
  assert.equal(access.current(),true)
  assert.match(messages[1].message,/恢复/)
  await advance(60000)
  assert.equal(calls.length,3)
  await access.checkOnEnable()
  assert.equal(access.current(),false)
  assert.equal(state.uid,'001234567')
  assert.equal(state.revoked,1)
})

test('开启复查取代未返回的启动查询，旧的拒绝和许可都不能改变新结果',async t=>{
  const startup=Promise.withResolvers(), next=Promise.withResolvers()
  const {access,events,calls,state,flush}=await setup(t,startup.promise,grant(),next.promise,denied)
  await access.checkOnEnable()
  startup.resolve(denied)
  await flush()
  assert.equal(access.current(),true)
  const delayed=access.checkOnEnable()
  await access.checkOnEnable()
  next.resolve(grant())
  await delayed
  assert.equal(access.current(),false)
  assert.equal(state.granted,1)
  assert.equal(state.revoked,1)
  assert.equal(calls.length,4)
  assert.equal(events.filter(e=>e.action==='enhanced_cancelled').length,2)
})

test('手动复查时绑定失效立即停用，无绑定或组件销毁后不再请求',async t=>{
  const {access,state,calls,scope,flush}=await setup(t,grant(),'invalid_binding',denied)
  await access.checkOnEnable()
  assert.equal(state.uid,'')
  assert.equal(access.current(),false)
  await access.checkOnEnable()
  assert.equal(calls.length,2)
  state.uid='001234568'
  await flush()
  scope.stop()
  await access.checkOnEnable()
  assert.equal(calls.length,3)
})

test('临时授权到期后立即核对其他账号，无权才关闭，之后仍按 06:00 检查',async t=>{
  const {access,state,calls,messages,advance}=await setup(t,grant(10000,2200),{...denied,refreshInMs:7800},grant())
  await advance(2199)
  assert.equal(access.current(),true)
  await advance(1)
  assert.equal(access.allowed,false)
  assert.equal(calls.length,2)
  assert.match(messages[0].message,/到期/)
  assert.equal(state.revoked,1)
  await advance(7800)
  assert.equal(access.allowed,true)
  assert.equal(calls.length,3)
})

test('到期或被拒时先暂停，切到另一份有效授权不重置偏好，拒绝期间不放行',async t=>{
  const other={...grant(),fallback:true}, pending=Promise.withResolvers()
  const {access,state,calls,messages,advance,events,flush}=await setup(t,grant(day,50),pending.promise,other)
  await advance(50)
  assert.equal(access.current(),false)
  pending.resolve(other)
  await flush()
  assert.ok(access.current())
  assert.equal(access.rejected('tracking_denied'),true)
  assert.equal(access.allowed,false)
  await flush()
  assert.ok(access.current())
  assert.equal(state.revoked,0)
  assert.equal(state.granted,1)
  assert.equal(calls.length,3)
  assert.deepEqual(messages,[])
  assert.equal(events.filter(x=>x.action==='enhanced_grant_fallback').length,2)
})

test('复查给出许可后立即再次被拒会暂停一分钟，不循环发送授权请求',async t=>{
  const {access,calls,advance,flush}=await setup(t,grant(),grant(),denied)
  access.rejected('tracking_denied')
  await flush()
  assert.ok(access.allowed)
  access.rejected('tracking_denied')
  assert.equal(access.current(),false)
  await advance(59999)
  assert.equal(calls.length,2)
  await advance(1)
  assert.equal(calls.length,3)
  assert.equal(access.current(),false)
})

test('补查跨日休眠，阻止旧授权读数，重复唤起合并为同一次请求',async t=>{
  const fresh=Promise.withResolvers()
  const {access,calls,flush}=await setup(t,grant(10000),fresh.promise)
  t.mock.timers.setTime(Date.now()+day*3)
  assert.equal(access.current(),false)
  document.dispatchEvent(new Event('visibilitychange'))
  window.dispatchEvent(new Event('pageshow'))
  window.dispatchEvent(new Event('focus'))
  assert.equal(calls.length,2)
  fresh.resolve(grant())
  await flush()
  assert.equal(access.allowed,true)
})

test('拒绝后保持隐藏，旧版本无接口、畸形响应和网络故障均不可沿用旧权限',async t=>{
  const {access,advance,messages,calls,flush}=await setup(t,'not_found',true,grant(0),grant(day,-1),denied,grant())
  assert.equal(access.allowed,false)
  for(let i=0;i<4;i++) {
    await advance(60000)
    assert.equal(access.current(),false)
  }
  window.dispatchEvent(new Event('online'))
  await flush()
  assert.equal(calls.length,5)
  assert.deepEqual(messages,[])
  await advance(day)
  assert.equal(access.allowed,true)
})

test('日切失败后暂停，重连立即复查；撤权仅影响追踪，不重复请求或清除绑定',async t=>{
  const {access,calls,state,messages,advance,flush}=await setup(t,grant(10000),'network','timeout',grant(),denied)
  await advance(10000)
  assert.equal(access.allowed,false)
  assert.match(messages[0].message,/暂停/)
  await advance(60000)
  assert.equal(messages.length,1)
  window.dispatchEvent(new Event('online'))
  await flush()
  assert.equal(access.allowed,true)
  assert.match(messages[1].message,/恢复/)
  assert.equal(access.rejected('send_failed'),false)
  assert.equal(access.rejected('tracking_denied'),true)
  assert.equal(access.allowed,false)
  await flush()
  assert.equal(calls.length,5)
  assert.equal(state.uid,'001234567')
  assert.equal(state.revoked,1)
  assert.match(messages[2].message,/撤销/)
})

test('临界点重新核对、换号、解绑和销毁期间迟到的授权无效',async t=>{
  const late=Promise.withResolvers()
  const {access,scope,state,calls,advance,flush}=await setup(t,grant(),'tracking_refresh',late.promise,denied,grant(),'invalid_binding')
  access.rejected('tracking_refresh')
  await flush()
  await advance(1000)
  assert.equal(access.allowed,false)
  state.uid='001234568'
  await flush()
  late.resolve(grant())
  await flush()
  assert.equal(access.allowed,false)
  state.uid=''
  state.uid='001234568'
  await flush()
  assert.equal(access.allowed,true)
  await advance(day)
  assert.equal(state.uid,'')
  assert.equal(access.current(),false)
  scope.stop()
  await advance(day)
  window.dispatchEvent(new Event('online'))
  assert.equal(calls.length,6)
})
