import { readFileSync } from 'node:fs'
import test from 'node:test'
import assert from 'node:assert/strict'
import { effectScope, proxyRefs, shallowReactive } from 'vue'
import { mockIPC, clearMocks } from '@tauri-apps/api/mocks'
import { emit } from '@tauri-apps/api/event'
import { panelCatalog, panelHotkey, panelKeyIssue, useLocalPanel } from '../src/enhanced-panel.ts'
import { journalTrace } from '../src/journal-actions.ts'

const flush = () => new Promise(resolve => setImmediate(resolve))
const event = (open, pinned, reason) => emit('local-panel-state', { open, pinned, reason })
const shortcut = session => emit('local-panel-state', { reason:'shortcut', session })
const keys = calls => calls.filter(c=>c.name==='local_panel_hotkey').map(c=>c.args.session)

function setup(t) {
  const db = new Map(), events = [], messages = [], calls = [], schedules = []
  const commands = { local_panel_available: () => true, local_panel_hotkey: () => true }
  Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{
    getItem:k=>db.get(k)??null, setItem:(k,v)=>db.set(k,v),
  }})
  globalThis.window = { crypto: globalThis.crypto }
  globalThis.isTauri = true
  mockIPC((name,args)=>{
    if (name==='journal_event') return events.push(args)
    calls.push({name,args})
    return commands[name]?.(args)
  },{shouldMockEvents:true})
  const state = shallowReactive({account:'001234567',session:3,allowed:false})
  const scope = effectScope()
  const panel = scope.run(()=>proxyRefs(useLocalPanel({
    account:()=>state.account, authorized:()=>state.allowed, session:()=>state.session,
    currentAccess:()=>state.allowed, rejected:()=>false, invalid:()=>false,
    items:[{kind:'creatures',id:'1',name:'测试生物',info:['海鱼 · 甲区'],qualityRank:2}],
    schedule:first=>schedules.push(first), show:(_,feature,msg,progress=false)=>messages.push({feature,msg,progress}),
  })))
  t.after(async()=>{
    scope.stop()
    await flush()
    clearMocks()
    delete globalThis.window
    delete globalThis.localStorage
    delete globalThis.isTauri
  })
  return { state,panel,commands,calls,events,messages,schedules,db,scope }
}

test('生物目录分类与品质来自现有资料，保留缺图和未知品质，不发送其他条目',()=>{
  const { rows } = JSON.parse(readFileSync('.catalog/items.json','utf8'))
  const catalog = panelCatalog(rows)
  const creatures = rows.filter(row=>row.kind==='creatures')
  assert.equal(catalog.length,creatures.length)
  assert.deepEqual(new Set(catalog.map(r=>r.cat)),new Set(['河鱼','海鱼','赶海生物','昆虫']))
  for (const [i,row] of catalog.entries()) {
    assert.equal(row.qualityRank,creatures[i].qualityRank??null)
    assert.equal(row.id,+creatures[i].id)
    if (creatures[i].icon) assert.match(row.icon,/^http:\/\/planetimg\.localhost\/[a-f0-9]{64}$/)
    else assert.equal(row.icon,'')
  }
  const koi = catalog.find(row=>row.name==='三色锦鲤')
  assert.match(koi.search,/ssjl/)
  assert.equal(koi.cat,'河鱼')
  assert.equal(panelCatalog([{...creatures[0],icon:'https://example.com/other'}])[0].icon,'')
})

test('仅授权且安装才展示，验证过期后忽略过时的探测，主开关关闭不可启动',async t=>{
  const { state,panel,commands,calls } = setup(t)
  await panel.toggle()
  assert.equal(calls.length,0)
  const pending=Promise.withResolvers()
  commands.local_panel_available=()=>pending.promise
  state.allowed=true
  state.allowed=false
  pending.resolve(true)
  await flush()
  assert.equal(panel.available,false)
  commands.local_panel_available=()=>false
  state.allowed=true
  await flush()
  assert.equal(panel.available,false)
  assert.equal(panelHotkey.value,'hidden')
  assert.deepEqual(keys(calls),[])
  state.allowed=false
  state.session=0
  commands.local_panel_available=()=>true
  state.allowed=true
  await flush()
  assert.equal(panel.available,true)
  assert.equal(panelHotkey.value,'off')
  await panel.toggle()
  assert.equal(panel.open,false)
  assert.ok(calls.every(c=>c.name==='local_panel_available'))
})

test('Alt+M 复用同一手动开关，拒绝忙时重复、过期会话以及关闭与失效后的回调',async t=>{
  const {state,panel,commands,calls,messages,schedules,events}=setup(t)
  state.allowed=true
  await flush()
  assert.equal(panelHotkey.value,'ready')
  assert.deepEqual(keys(calls),[3])
  await shortcut(2)
  assert.equal(panel.open,false)
  const opening=Promise.withResolvers()
  commands.local_panel_open=()=>opening.promise
  await shortcut(3)
  assert.equal(panel.busy,true)
  await shortcut(3)
  assert.equal(calls.filter(c=>c.name==='local_panel_open').length,1)
  opening.resolve()
  await flush()
  assert.equal(panel.open,true)
  await shortcut(3)
  await flush()
  assert.equal(panel.open,false)
  assert.deepEqual(schedules,[true,false])
  assert.ok(messages.some(m=>m.msg.includes('已打开')))
  assert.ok(messages.some(m=>m.msg==='已关闭'))
  state.session=0
  await shortcut(3)
  await flush()
  assert.equal(panelHotkey.value,'off')
  state.session=4
  await flush()
  await shortcut(3)
  assert.equal(panel.open,false)
  state.allowed=false
  await shortcut(4)
  await flush()
  assert.deepEqual(keys(calls),[3,0,4,0])
  assert.equal(panelHotkey.value,'hidden')
  assert.deepEqual(schedules,[true,false])
  for(const phase of ['ready','released','pressed','ignored','busy'])
    assert.ok(events.some(e=>e.action==='enhanced_panel_hotkey_'+phase),phase)
  assert.doesNotMatch(JSON.stringify(events),/00123456|测试生物|甲区/)
})

test('Alt+M 冲突或注册异常有提示，保留手动按钮；重新绑定和卸载释放注册',async t=>{
  const {state,panel,commands,calls,messages,events,scope}=setup(t)
  commands.local_panel_hotkey=({session})=>session===0
  state.allowed=true
  await flush()
  assert.equal(panelKeyIssue.value,'已占用')
  assert.match(messages.at(-1).msg,/Alt\+M.*占用/)
  await shortcut(3)
  assert.equal(panel.open,false)
  await panel.toggle()
  assert.equal(panel.open,true)
  await panel.toggle()
  commands.local_panel_hotkey=({session})=>{if(session) throw 'window';return true}
  state.session=4
  await flush()
  assert.equal(panelKeyIssue.value,'不可用')
  assert.match(messages.at(-1).msg,/可手动/)
  commands.local_panel_hotkey=()=>true
  state.account='001234568'
  await flush()
  assert.equal(panelHotkey.value,'ready')
  scope.stop()
  await flush()
  assert.equal(panelHotkey.value,'hidden')
  assert.deepEqual(keys(calls),[3,0,4,0,4,0])
  assert.ok(events.some(e=>e.action==='enhanced_panel_hotkey_conflict'))
  assert.ok(events.some(e=>e.action==='enhanced_panel_hotkey_failed'))
})

test('Alt+M 注册尚未完成时换会话，晚到的占用结果不提示也不影响下一次注册',async t=>{
  const {state,panel,commands,calls,messages}=setup(t)
  const first=Promise.withResolvers(),release=Promise.withResolvers()
  commands.local_panel_hotkey=({session})=>session===3?first.promise:session===0?release.promise:true
  state.allowed=true
  await flush()
  state.session=0
  state.session=5
  await flush()
  assert.deepEqual(keys(calls),[3])
  first.resolve(false)
  await flush()
  assert.deepEqual(keys(calls),[3,0])
  await shortcut(5)
  assert.equal(panel.open,false)
  assert.equal(messages.length,0)
  release.resolve(true)
  await flush()
  assert.deepEqual(keys(calls),[3,0,5])
  await shortcut(5)
  await flush()
  assert.equal(panel.open,true)
})

test('独立开关，窗口自身置顶与关闭事件，按账号只保存偏好，切图清空，浮窗和诊断脱敏',async t=>{
  const { state,panel,calls,events,messages,schedules,db }=setup(t)
  state.allowed=true
  await flush()
  assert.deepEqual(panel.settings,{interval:.5,pinned:true,opacity:100})
  assert.equal(panel.open,false)
  await panel.toggle()
  assert.equal(panel.open,true)
  assert.equal(calls.at(-1).args.catalog.length,1)
  assert.equal(calls.at(-1).args.session,3)
  const log=journalTrace()
  panel.ready(log)
  await panel.wait(log)
  await panel.wait(log)
  assert.equal(calls.filter(c=>c.name==='local_panel_wait').length,1)
  panel.ready(log)
  await panel.set({interval:0})
  await panel.set({interval:.25})
  await panel.set({opacity:49})
  assert.equal(db.size,0)
  await panel.set({interval:.2})
  await panel.set({opacity:70})
  await event(true,false)
  assert.deepEqual(panel.settings,{interval:.2,pinned:false,opacity:70})
  await event(false,false)
  assert.equal(panel.open,false)
  assert.deepEqual(schedules,[true,false,false])
  const account=state.account
  state.account='001234568'
  assert.deepEqual(panel.settings,{interval:.5,pinned:true,opacity:100})
  state.account=account
  await flush()
  assert.deepEqual(panel.settings,{interval:.2,pinned:false,opacity:70})
  assert.equal(panel.open,false)
  assert.deepEqual(JSON.parse([...db.values()][0]),panel.settings)
  await panel.toggle()
  state.allowed=false
  assert.equal(panel.open,false)
  assert.equal(panel.available,false)
  assert.equal(calls.at(-1).name,'local_panel_close')
  assert.ok(messages.length && messages.every(m=>m.feature==='panel'))
  for (const phase of ['opening','opened','ready','waiting','closed','invalid','preferences'])
    assert.ok(events.some(e=>e.action==='enhanced_panel_'+phase),phase)
  assert.doesNotMatch(JSON.stringify([events,messages]),/00123456|测试生物|甲区/)
})

test('生物名称复制只提示实际结果，不带剪贴板内容，不改变置顶或触发采集',async t=>{
  const {state,panel,messages,schedules,db}=setup(t)
  state.allowed=true
  await flush()
  await panel.toggle()
  messages.length=0
  await event(true,false,'creature_copied')
  await event(true,false,'creature_copy_failed')
  assert.deepEqual(messages.map(m=>m.msg),['生物名称已复制','生物名称复制失败，请重试'])
  assert.ok(messages.every(m=>m.feature==='panel' && !m.progress))
  assert.deepEqual(schedules,[true])
  assert.equal(panel.settings.pinned,true)
  assert.equal(db.size,0)
  await panel.toggle()
  messages.length=0
  await event(true,false,'creature_copied')
  assert.equal(messages.length,0)
})

test('筛选保存只转发固定结果，快速切换分类不打扰，不影响置顶或采集',async t=>{
  const {state,panel,messages,events,schedules,db}=setup(t)
  state.allowed=true
  await flush()
  await panel.toggle()
  messages.length=0
  await event(true,false,'saved')
  assert.equal(messages.length,0)
  await event(true,false,'filters')
  await event(true,false,'storage')
  await event(true,false,'unreadable')
  assert.deepEqual(messages.map(m=>m.msg),['筛选已应用并保存','筛选本次生效，未能保存','无法读取筛选，已使用默认条件'])
  assert.equal(events.filter(e=>e.action==='enhanced_panel_preferences').length,2)
  assert.equal(events.filter(e=>e.action==='enhanced_panel_storage').length,2)
  assert.deepEqual(schedules,[true])
  assert.equal(panel.settings.pinned,true)
  assert.equal(db.size,0)
})

test('同图连续失败只保留三秒，恢复取消清空，超过期限只清一次，过图和撤权不延迟',async t=>{
  const {state,panel,calls,messages,events}=setup(t)
  t.mock.timers.enable({apis:['setTimeout']})
  const tick=ms=>t.mock.timers.tick(ms)
  const clears=()=>calls.filter(c=>c.name==='local_panel_wait').length
  const log=journalTrace()
  state.allowed=true
  await flush()
  await panel.toggle()
  assert.equal(panel.hold(log,'没有首帧'),false)
  panel.ready(log)
  messages.length=0
  assert.equal(panel.hold(log,'重试'),true)
  tick(2999)
  assert.equal(clears(),0)
  panel.ready(log)
  tick(3001)
  assert.equal(clears(),0)
  assert.equal(messages.length,0)
  panel.hold(log,'重试')
  for(let i=0;i<5;i++){tick(500);panel.hold(log,'重试')}
  tick(499)
  assert.equal(clears(),0)
  tick(1)
  await flush()
  assert.equal(clears(),1)
  panel.hold(log,'重试')
  tick(4000)
  assert.equal(clears(),1)
  assert.equal(messages.length,1)
  panel.ready(log)
  assert.equal(messages.at(-1).msg,'窗口已更新')
  panel.hold(log,'重试')
  await panel.wait(log)
  assert.equal(clears(),2)
  panel.ready(log)
  tick(3000)
  assert.equal(clears(),2)
  panel.hold(log,'重试')
  state.allowed=false
  assert.equal(panel.open,false)
  tick(3000)
  assert.equal(clears(),2)
  for (const [phase,count] of [['hold',4],['stale',1],['recovered',2]]) {
    assert.equal(events.filter(e=>e.action==='enhanced_panel_'+phase).length,count)
  }
})

test('旧窗可立即关闭，重开保留点击但等旧帧及清空命令完成，等待中撤权取消创建',async t=>{
  const {state,panel,calls,commands}=setup(t)
  const opens=()=>calls.filter(c=>c.name==='local_panel_open').length
  state.allowed=true
  await flush()
  await panel.toggle()
  panel.ready(journalTrace())
  const oldRead=Promise.withResolvers(), oldWait=Promise.withResolvers()
  panel.deliver(oldRead.promise)
  commands.local_panel_wait=()=>oldWait.promise
  const clearing=panel.wait(journalTrace())
  await panel.toggle()
  assert.equal(panel.open,false)
  const opening=panel.toggle()
  assert.equal(panel.busy,true)
  assert.equal(opens(),1)
  oldRead.resolve()
  await flush()
  assert.equal(opens(),1)
  oldWait.reject('disabled')
  await clearing
  await opening
  assert.equal(opens(),2)
  assert.equal(panel.open,true)
  const last=Promise.withResolvers()
  panel.deliver(last.promise)
  await event(false,true)
  const attempt=panel.toggle()
  state.allowed=false
  last.resolve()
  await attempt
  assert.equal(opens(),2)
  assert.equal(panel.open,false)
})

test('撤销在途打开，开窗和窗口设置失败不谎报成功，离开会话停用',async t=>{
  const { state,panel,commands,calls,events }=setup(t)
  state.allowed=true
  await flush()
  const late=Promise.withResolvers()
  commands.local_panel_open=()=>late.promise
  const opening=panel.toggle()
  state.session=0
  late.resolve()
  await opening
  assert.equal(panel.open,false)
  assert.equal(calls.filter(c=>c.name==='local_panel_close').length,1)
  state.session=5
  commands.local_panel_open=()=>{throw 'plugin'}
  await panel.toggle()
  assert.equal(panel.open,false)
  assert.match(panel.status,/校验/)
  commands.local_panel_open=()=>{}
  await panel.toggle()
  commands.local_panel_set=()=>{throw 'window'}
  await panel.set({opacity:65})
  assert.equal(panel.settings.opacity,100)
  state.session=0
  assert.equal(panel.open,false)
  assert.equal(calls.at(-1).name,'local_panel_close')
  assert.equal(events.filter(e=>e.action==='enhanced_panel_failed').length,2)
})

test('创建窗口时先收到关闭信号，保留命令失败原因，启动超时单独反馈并停用',async t=>{
  const { state,panel,commands,messages,schedules,events }=setup(t)
  state.allowed=true
  await flush()
  commands.local_panel_open=async()=>{await event(false,true);throw 'window'}
  await panel.toggle()
  assert.equal(panel.status,'打开插件窗口失败')
  assert.ok(!messages.some(m=>m.msg==='已关闭'))
  commands.local_panel_open=async()=>{await event(false,true)}
  await panel.toggle()
  assert.equal(panel.open,false)
  assert.equal(messages.at(-1).msg,'已关闭')
  assert.deepEqual(schedules,[])
  commands.local_panel_open=()=>{}
  await panel.toggle()
  await event(false,true,'timeout')
  assert.equal(panel.open,false)
  assert.equal(panel.busy,false)
  assert.match(panel.status,/启动超时/)
  assert.equal(messages.at(-1).msg,panel.status)
  assert.deepEqual(schedules,[true,false])
  assert.ok(events.some(e=>e.action==='enhanced_panel_timeout'))
})
