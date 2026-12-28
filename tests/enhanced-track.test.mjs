import test from 'node:test'
import assert from 'node:assert/strict'
import { effectScope, proxyRefs, shallowReactive } from 'vue'
import { creatureAlerts, readTracking, trackingOwner, validInterval } from '../src/enhanced-track.ts'
import { useTracking } from '../src/components/useTracking.ts'

const names = ['美丽月蝶鱼','三色锦鲤','青鳉']
const items = names.map((name,i)=>({kind:'creatures', id:String(i+1), name, qualityRank:[3,3,2][i]}))
const settings = {...readTracking(null),enabled:true}
const home = {uid:'001234567',nick:'测试星',starCode:'HOME1234'}
const visit = {uid:'001234568',nick:'小星',starCode:'AWAY1234'}
const fish = {id:1,key:'first',rainbow:true,star:3,codex:3,zone:'左上'}
const koi = {id:2,key:'second',rainbow:false,star:2,codex:0,zone:'右下'}
const blue = {id:3,key:'third',rainbow:false,star:3,codex:1,zone:'中间'}

test('追踪默认关、5 秒，焕彩与图鉴默认开，老设置升级不会自动启用金色提醒',()=>{
  assert.deepEqual(readTracking(null), {enabled:false,interval:5,rainbow:true,gold:false,journal:true})
  assert.deepEqual(readTracking('{"enabled":true,"interval":8,"rainbow":false}'),{...settings,interval:8,rainbow:false})
  assert.equal(readTracking('{"gold":true}').gold,true)
  assert.equal(readTracking('{"gold":"true"}').gold,false)
  for (const n of [NaN,0,-1,1.2,'10',3601]) assert.equal(validInterval(n),false)
  for (const n of [1,5,60,3600]) assert.equal(validInterval(n),true)
})

test('按个体去重，按一轮合并，焕彩与图鉴重叠时显示两个标签',()=>{
  const alerts=creatureAlerts(items)
  const rows=[blue,koi,fish,koi]
  assert.equal(alerts.collect(rows,readTracking(null),home),undefined)
  assert.deepEqual(alerts.collect(rows,settings,home),{
    count:3,gold:false,message:{title:'生物追踪 · 3 个目标', lines:[
      {style:'quote',text:'房主 测试星 · UID 001234567 · 星空码 HOME1234'},
      {style:'bold',text:'✨ 焕彩 · 美丽月蝶鱼（左上）'},
      {style:'text',text:'📖 新图鉴 · 三色锦鲤（右下）'},
      {style:'text',text:'⭐ 可升星 · 青鳉 1→3 星（中间）'},
    ]},
  })
  assert.equal(alerts.collect([...rows,{...fish,zone:'右侧'}],settings,home),undefined)
  assert.equal(alerts.collect([{...koi,key:'new',rainbow:true}],settings,home).message.lines[1].text,'✨ 焕彩 / 新图鉴 · 三色锦鲤（右下）')
  alerts.reset()
  assert.equal(alerts.collect([{...blue,rainbow:true}],settings,home).message.lines[1].text,'✨ 焕彩 / 可升星 · 青鳉 1→3 星（中间）')
  assert.equal(alerts.collect(rows,{...settings,journal:false},home).count,1)
  assert.equal(alerts.collect(rows,{...settings,rainbow:false},home).count,1)
})

test('同一房主按个体标识去重，变序号、移动、变标签不重报，同物种相同序号的另一只仍可提醒',()=>{
  const alerts=creatureAlerts(items)
  const a={...fish,key:'1/9007199254740992/7'}
  const b={...fish,key:'1/9007199254740993/7'}
  const moved={...a,key:'1/9007199254740992/8',zone:'右侧',rainbow:false,codex:1}
  const first=alerts.collect([a,moved],settings,home)
  assert.equal(first.count,1)
  assert.equal(alerts.collect([],settings,home),undefined)
  assert.equal(alerts.collect([moved],settings,{uid:home.uid,nick:'改名'}),undefined)
  const next=alerts.collect([moved,b],{...settings,gold:true},home)
  assert.equal(next.count,1)
  assert.equal(next.gold,false)
  assert.equal(next.message.lines[1].text,'✨ 焕彩 · 美丽月蝶鱼（左上）')
  assert.equal(alerts.collect([a,b],settings,visit).count,2)
  assert.equal(alerts.collect([a,b],settings,home),undefined)
  alerts.collect(Array.from({length:4096},(_,i)=>({...fish,key:'1/'+(i+1)+'/7'})),settings,home)
  assert.equal(alerts.collect([a],settings,home),undefined)
  alerts.reset()
  assert.equal(alerts.collect([a,b],settings,home).count,2)
})

test('金色仅限明确非焕彩的金色种类，金色与图鉴合并，焕彩优先',()=>{
  const missing = {...koi,id:4,key:'unranked'}
  const alerts=creatureAlerts([...items,{kind:'creatures',id:'4',name:'未知'}])
  const onlyGold={...settings,gold:true,rainbow:false,journal:false}
  assert.equal(alerts.collect([fish,blue,missing,{...koi,rainbow:null}],onlyGold,visit),undefined)
  assert.equal(alerts.collect([{...koi,codex:4}],settings,visit),undefined)
  const result=alerts.collect([{...koi,star:null,codex:null},koi],onlyGold,visit)
  assert.equal(result.gold,true)
  assert.equal(result.count,1)
  assert.deepEqual(result.message.lines[1],{text:'🟡 金色 · 三色锦鲤（右下）',style:'bold'})
  assert.equal(alerts.collect([koi],settings,visit),undefined)
  alerts.reset()
  const mixed = alerts.collect([blue,koi,fish,{...koi,key:'other',codex:1}],{...settings,gold:true},visit)
  assert.deepEqual(mixed.message.lines.map(x=>x.text),[
    '房主 小星 · UID 001234568 · 星空码 AWAY1234',
    '✨ 焕彩 · 美丽月蝶鱼（左上）',
    '🟡 金色 / 新图鉴 · 三色锦鲤（右下）',
    '🟡 金色 / 可升星 · 三色锦鲤 1→2 星（右下）',
    '⭐ 可升星 · 青鳉 1→3 星（中间）',
  ])
})

test('房主行禁止换行和伪造提及，忽略异常星空码，房主缺失不会占用去重',()=>{
  const alerts=creatureAlerts(items)
  for(const owner of [undefined,{}, {uid:'000000000'}, {uid:'abcd'}, {uid:'1234567890'}])
    assert.equal(alerts.collect([koi],settings,owner),undefined)
  const out=alerts.collect([koi],settings,{...visit,nick:'伪装\n换行',starCode:'AWAY1234\n'})
  assert.equal(out.message.lines[0].text,'房主 UID 001234568')
  assert.equal(out.message.ownerUid,visit.uid)
  assert.doesNotMatch(JSON.stringify(out),/伪装|换行|AWAY1234|星空码|starCode/)
  assert.deepEqual(trackingOwner({...home,nick:'<@all>'}),{...home,nick:'＜＠all＞'})
  for(const starCode of ['1234567','123456789','1234abcd','1234-ABC','１２３４５６７８','',null,12345678])
    assert.equal(trackingOwner({...visit,starCode}).starCode,undefined)
  for (const nick of ['星\u202e伪装','星\u200b星','星'.repeat(17),'','\u2028'])
    assert.equal(trackingOwner({...visit,nick}).nick,'')
})

test('跳过无资料、方位异常、星级未知或达标个体，单次消息长度受限',()=>{
  const alerts=creatureAlerts(items)
  assert.equal(alerts.collect([
    {...fish,id:999}, {...fish,zone:'144.2,319'}, {...fish,key:''}, {...blue,codex:null},
    {...blue,codex:4}, {...blue,codex:3}, {...koi,star:null}, {...koi,star:0},
  ],settings,home),undefined)
  const many=Array.from({length:40},(_,i)=>({kind:'creatures',id:String(i+10),name:'测试河鱼'+i}))
  const result=creatureAlerts([...items,...many]).collect([
    ...many.map(x=>({...koi,key:x.id,id:Number(x.id)})),fish,
  ],settings,home)
  assert.equal(result.count,41)
  assert.equal(result.message.lines.length,10)
  assert.ok([...result.message.lines.map(x=>x.text).join('')].length<=300)
  assert.match(result.message.lines[1].text,/^✨ 焕彩/)
  assert.equal(result.message.lines.at(-1).text,'另有 33 个目标')
  const repeated = creatureAlerts(items).collect([fish,{...fish,key:'duplicate'}],settings,home)
  assert.equal(repeated.message.lines[1].text,'✨ 焕彩 · 美丽月蝶鱼（左上） ×2')
  const longNames = many.map(x=>({...x,name:'测试生物'.repeat(6)+x.id}))
  const longRows=longNames.map(x=>({...koi,key:x.id,id:Number(x.id),zone:'左侧',star:3,codex:1}))
  const long=creatureAlerts(longNames).collect(longRows,settings,{...home,nick:'鱼'.repeat(16)})
  assert.ok([...long.message.lines.map(x=>x.text).join('')].length<=300)
  assert.match(long.message.lines.at(-1).text,/另有/)
  assert.ok(!Object.hasOwn(long.message,'ownerUid'))
  const lookup=creatureAlerts(longNames).collect(longRows,settings,{uid:home.uid,nick:'鱼'.repeat(16)})
  assert.equal(lookup.message.ownerUid, home.uid)
  assert.ok(lookup.message.lines[0].text.endsWith('UID '+home.uid))
  assert.deepEqual(lookup.message.lines.slice(1),long.message.lines.slice(1))
  assert.ok([...lookup.message.lines.map(x=>x.text).join('')].length+15<=300)
})

function setup(t) {
  const db = new Map(), messages = [], sends = []
  Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{
    getItem:k=>db.get(k)??null, setItem:(k,v)=>db.set(k,v),
  }})
  const scope=effectScope()
  const state=shallowReactive({account:'001234567',session:3,reads:0,schedules:0,allowed:true})
  const opts={
    account:()=>state.account, session:()=>state.session, items,
    authorized:()=>state.allowed, currentAccess:()=>state.allowed,
    rejected:e=>{ if(e!=='tracking_denied')return false; state.allowed=false;return true },
    schedule:()=>state.schedules++,
    read:async()=>{ state.reads++;return [fish] },
    show:(_log,feature,message)=>messages.push({feature,message}),
    notify:async(session,message)=>sends.push({session,message}),
    notifyError:(_log,e)=>e, failure:()=> '资料未就绪',
  }
  const track=scope.run(()=>proxyRefs(useTracking(opts)))
  t.after(()=>{scope.stop();delete globalThis.localStorage})
  return {track,opts,state,messages,sends,db}
}

test('旧偏好不能绕过授权，失去权限时丢弃迟到读数，重新授权后默认关闭',async t=>{
  const {track,state,sends,opts,db}=setup(t)
  track.set({enabled:true})
  state.allowed=false
  assert.equal(track.active,false)
  await track.scan(home)
  assert.equal(state.reads,0)
  state.allowed=true
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const scanning=track.scan(home)
  state.allowed=false
  state.allowed=true
  late.resolve([fish])
  await scanning
  assert.equal(sends.length,0)
  track.turnOff(true)
  assert.equal(readTracking([...db.values()][0]).enabled,false)
  assert.equal(track.active,false)
})

test('带上追踪标识，Bot 拒绝后停止扫描',async t=>{
  const {track,state,opts}=setup(t)
  track.set({enabled:true})
  const features=[]
  opts.notify=async (_id,_message,_log,feature)=>{features.push(feature);throw 'tracking_denied'}
  await track.scan(home)
  // 群通知异步执行，不阻塞扫描。等拒绝回执处理完再模拟下一轮。
  await new Promise(resolve=>setImmediate(resolve))
  await track.scan(visit,true)
  assert.deepEqual(features,['tracking'])
  assert.equal(state.reads,1)
  assert.equal(track.active,false)
})

test('开启及切图即时扫描，同一地图去重，所有提醒关闭时跳过，换账号默认关',async t=>{
  const {track,state,messages,sends}=setup(t)
  await track.scan()
  assert.equal(state.reads,0)
  track.set({enabled:true})
  assert.equal(state.schedules,1)
  await track.scan(home)
  await track.scan(home)
  await track.scan()
  assert.equal(sends.length,1)
  await track.scan(visit,true)
  assert.equal(sends.length,2)
  track.set({journal:false})
  track.set({rainbow:false})
  assert.equal(track.active,false)
  await track.scan()
  assert.equal(state.reads,4)
  state.account='001234568'
  assert.equal(track.settings.enabled,false)
  assert.ok(messages.every(m=>m.feature==='tracking'))
  assert.ok(messages.some(m=>m.message.includes('已发送')))
})

test('同一房主重查、资料暂缺、开关和授权暂停不重发，换账号重新计数',async t=>{
  const {track,opts,state,sends}=setup(t)
  track.set({enabled:true})
  const late=Promise.withResolvers()
  opts.notify=async (_,message)=>{ sends.push(message); await late.promise }
  await track.scan(home)
  await track.scan(home,true)
  await track.scan(undefined,true)
  await track.scan(home)
  track.set({enabled:false})
  track.set({enabled:true})
  await track.scan(home)
  track.reset()
  state.allowed=false
  state.allowed=true
  await track.scan(home)
  assert.equal(sends.length,1)
  late.resolve()
  await track.scan(visit,true)
  await track.scan(home,true)
  assert.equal(sends.length,2)
  state.account='001234569'
  track.set({enabled:true})
  await track.scan(home)
  assert.equal(sends.length,3)
})

test('单开金色即可扫描，切换时持久化和浮窗反馈，诊断不带房主详情或星空码',async t=>{
  const events=[]
  globalThis.isTauri=true
  globalThis.window={__TAURI_INTERNALS__:{async invoke(name,args){
    assert.equal(name,'journal_event')
    events.push(args)
  }}}
  t.after(()=>{delete globalThis.window;delete globalThis.isTauri})
  const {track,state,messages,sends,opts,db}=setup(t)
  track.set({enabled:true})
  track.set({journal:false})
  track.set({rainbow:false})
  track.set({gold:true})
  assert.equal(track.active,true)
  assert.equal(state.schedules,3)
  assert.equal(readTracking([...db.values()][0]).gold,true)
  assert.ok(messages.some(m=>m.message==='金色提醒已开启'))
  opts.read=async()=>[koi]
  await track.scan(home)
  assert.equal(sends.length,1)
  assert.equal(sends[0].message.lines[1].text,'🟡 金色 · 三色锦鲤（右下）')
  await track.scan(home,true)
  assert.equal(sends.length,1)
  await track.scan({uid:visit.uid,nick:''},true)
  assert.equal(sends[1].message.lines[0].text,'房主 UID 001234568')
  await track.scan(undefined,true)
  await track.scan()
  assert.equal(messages.filter(m=>m.message.includes('未确认房主')).length,1)
  track.set({gold:false})
  assert.equal(track.active,false)
  assert.match(track.status,/所有提醒都已关闭/)
  assert.ok(messages.some(m=>m.message.startsWith('金色提醒已关闭')))
  assert.equal(readTracking([...db.values()][0]).gold,false)
  for(const step of ['gold_on','owner_named','owner_uid','owner_code','gold_hit','owner_missing','gold_off','individual_seen','map_changed'])
    assert.ok(events.some(e=>e.action==='enhanced_track_'+step),step)
  assert.doesNotMatch(JSON.stringify([events,messages]),/00123456|测试星|小星|HOME1234|AWAY1234|三色锦鲤/)
})

test('定时扫描沿用同一房主，最新快照缺失时不补旧码，切图立即丢弃旧结果',async t=>{
  const {track,opts,sends,state}=setup(t)
  track.set({enabled:true})
  let i=0
  const read=async()=>[{...fish,key:String(i++)}]
  opts.read=read
  await track.scan(home)
  await track.scan()
  assert.deepEqual(sends[1].message.lines[0],sends[0].message.lines[0])
  await track.scan({uid:home.uid,nick:home.nick})
  await track.scan()
  assert.ok(sends.slice(2).every(x=>x.message.lines[0].text==='房主 测试星 · UID 001234567'))
  assert.ok(sends.slice(2).every(x=>x.message.ownerUid===home.uid))
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const pending=track.scan()
  await track.scan(visit,true)
  late.resolve([fish])
  await pending
  assert.equal(sends.length,4)
  opts.read=read
  await track.scan()
  assert.equal(sends[4].message.lines[0].text,'房主 小星 · UID 001234568 · 星空码 AWAY1234')
  assert.equal(Object.hasOwn(sends[4].message,'ownerUid'),false)
  await track.scan({uid:'',nick:'未确认'},true)
  await track.scan()
  assert.equal(sends.length,5)
  state.account='001234569'
  track.set({enabled:true})
  await track.scan()
  assert.equal(sends.length,5)
})

test('同 UID 名片更新时不能用新扫描结果发送先前星空码',async t=>{
  const {track,opts,sends}=setup(t)
  track.set({enabled:true})
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const pending=track.scan(home)
  await track.scan({uid:home.uid,nick:home.nick})
  late.resolve([fish])
  await pending
  assert.equal(sends.length,0)
  opts.read=async()=>[fish]
  await track.scan()
  assert.equal(sends[0].message.lines[0].text,'房主 测试星 · UID 001234567')
  await track.scan(home)
  assert.equal(sends.length,1)
})

test('关闭后丢弃迟到数据；结果不明跳过，重复失败去重；限流后不刷屏',async t=>{
  const {track,opts,state,messages}=setup(t)
  track.set({enabled:true})
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const scan=track.scan(home)
  state.session=0
  late.resolve([fish])
  await scan
  state.session=5
  let calls=0
  opts.read=async()=>[fish]
  opts.notify=async()=>{calls++;throw calls===1?'send_timeout':'rate_limited'}
  await track.scan(home)
  await track.scan(home)
  assert.equal(calls,1)
  await track.scan(visit,true)
  opts.read=async()=>[koi]
  await track.scan()
  assert.equal(calls,2)
  opts.read=async()=>{throw 'layout'}
  await track.scan()
  await track.scan()
  assert.equal(messages.filter(m=>m.message.includes('未就绪')).length,1)
  assert.ok(!messages.some(m=>m.message.includes('已发送')))
})
