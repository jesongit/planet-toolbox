import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { compile, effectScope, h, proxyRefs, shallowReactive } from 'vue'
import { parse } from 'vue/compiler-sfc'
import { renderToString } from 'vue/server-renderer'
import { creatureAlerts, readTracking, targetBanner, trackingOwner, validInterval } from '../src/enhanced-track.ts'
import { useTracking } from '../src/components/useTracking.ts'
import { marketSchedule } from '../src/enhanced-schedule.ts'

const names = ['美丽月蝶鱼','三色锦鲤','青鳉']
const items = names.map((name,i)=>({kind:'creatures', id:String(i+1), name, qualityRank:[3,3,2][i]}))
const settings = {...readTracking(null),enabled:true,rainbow:true,gold:false}
function groupAlerts(items) {
  const alerts = creatureAlerts(items)
  return {
    collect: (rows, prefs, owner) => alerts.collect(alerts.match(rows, prefs), owner),
    reset: alerts.reset,
  }
}
const home = {uid:'001234567',nick:'测试星',starCode:'HOME1234'}
const visit = {uid:'001234568',nick:'小星',starCode:'AWAY1234'}
const fish = {id:1,key:'first',rainbow:true,star:3,codex:3,zone:'左上'}
const koi = {id:2,key:'second',rainbow:false,star:2,codex:0,zone:'右下'}
const blue = {id:3,key:'third',rainbow:false,star:3,codex:1,zone:'中间'}

test('追踪默认关、5 秒，初次仅选金色，已有偏好不改变，旧设置不会自动开金色',()=>{
  assert.deepEqual(readTracking(null), {enabled:false,interval:5,rainbow:false,gold:true,skipSelf:false,help:false})
  for (const journal of [true,false]) {
    assert.deepEqual(readTracking(JSON.stringify({...settings,journal})),settings)
    assert.deepEqual(readTracking(JSON.stringify({enabled:true,rainbow:true,journal})),settings)
  }
  assert.deepEqual(readTracking('{"enabled":true,"interval":8,"rainbow":false}'),{...settings,interval:8,rainbow:false})
  assert.deepEqual(readTracking('{}'),readTracking(null))
  assert.deepEqual(readTracking(JSON.stringify(settings)),settings)
  assert.equal(readTracking('{"skipSelf":"true"}').skipSelf,false)
  assert.equal(readTracking('{"gold":true}').gold,true)
  assert.equal(readTracking('{"gold":"true"}').gold,false)
  for (const n of [NaN,0,-1,1.2,'10',3601]) assert.equal(validInterval(n),false)
  for (const n of [1,5,60,3600]) assert.equal(validInterval(n),true)
})

test('群消息仅计入选中的品质，焕彩与图鉴重叠时不含图鉴标签或星级',()=>{
  const alerts=groupAlerts(items)
  const rows=[blue,koi,fish,koi]
  assert.equal(alerts.collect(rows,readTracking(null),home),undefined)
  assert.deepEqual(alerts.collect(rows,settings,home),{
    count:1,gold:false,message:{title:'生物追踪 · 1 个目标', lines:[
      {style:'quote',text:'UID 001234567 · 星空码 HOME1234'},
      {style:'bold',text:'✨ 焕彩 · 美丽月蝶鱼（左上）'},
    ]},
  })
  assert.equal(alerts.collect([...rows,{...fish,zone:'右侧'}],settings,home),undefined)
  assert.equal(alerts.collect([{...koi,key:'new',rainbow:true}],settings,home).message.lines[1].text,'✨ 焕彩 · 三色锦鲤（右下）')
  assert.equal(alerts.collect(rows,{...settings,gold:true},home).count,1)
  alerts.reset()
  assert.equal(alerts.collect([{...blue,rainbow:true}],settings,home).message.lines[1].text,'✨ 焕彩 · 青鳉（中间）')
  assert.equal(alerts.collect(rows,{...settings,rainbow:false},home),undefined)
})

test('同一房主按个体标识去重，变序号、移动、变标签不重报，同物种相同序号的另一只仍可提醒',()=>{
  const alerts=groupAlerts(items)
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

test('金色仅限明确非焕彩的金色种类，群里合并不同图鉴进度的同种目标，焕彩优先',()=>{
  const missing = {...koi,id:4,key:'unranked'}
  const alerts=groupAlerts([...items,{kind:'creatures',id:'4',name:'未知'}])
  const onlyGold={...settings,gold:true,rainbow:false}
  assert.equal(alerts.collect([fish,blue,missing,{...koi,rainbow:null}],onlyGold,visit),undefined)
  assert.equal(alerts.collect([{...koi,codex:4}],settings,visit),undefined)
  const result=alerts.collect([{...koi,star:null,codex:null},koi],onlyGold,visit)
  assert.equal(result.gold,true)
  assert.equal(result.count,1)
  assert.deepEqual(result.message.lines[1],{text:'🟡 金色 · 三色锦鲤（右下）',style:'bold'})
  assert.equal(alerts.collect([koi],settings,visit),undefined)
  alerts.reset()
  const mixed = alerts.collect([blue,koi,fish,{...koi,key:'other',codex:1}],{...settings,gold:true},visit)
  assert.equal(mixed.count,3)
  assert.deepEqual(mixed.message.lines.map(x=>x.text),[
    'UID 001234568 · 星空码 AWAY1234',
    '✨ 焕彩 · 美丽月蝶鱼（左上）',
    '🟡 金色 · 三色锦鲤（右下） ×2',
  ])
})

test('房主行禁止换行和伪造提及，忽略异常星空码，房主缺失不会占用去重',()=>{
  const alerts=groupAlerts(items)
  for(const owner of [undefined,{}, {uid:'000000000'}, {uid:'abcd'}, {uid:'1234567890'}])
    assert.equal(alerts.collect([fish],settings,owner),undefined)
  const out=alerts.collect([fish],settings,{...visit,nick:'伪装\n换行',starCode:'AWAY1234\n'})
  assert.equal(out.message.lines[0].text,'UID 001234568')
  assert.equal(out.message.ownerUid,visit.uid)
  assert.doesNotMatch(JSON.stringify(out),/伪装|换行|AWAY1234|星空码|starCode/)
  assert.deepEqual(trackingOwner({...home,nick:'<@all>'}),{uid:home.uid,starCode:home.starCode})
  for(const starCode of ['1234567','123456789','1234abcd','1234-ABC','１２３４５６７８','',null,12345678])
    assert.equal(trackingOwner({...visit,starCode}).starCode,undefined)
  for (const nick of ['星\u202e伪装','星\u200b星','星'.repeat(17),'','\u2028'])
    assert.ok(!('nick' in trackingOwner({...visit,nick})))
})

test('跳过无资料、方位异常、星级未知或达标个体，单次消息长度受限',()=>{
  const alerts=groupAlerts(items)
  assert.deepEqual(creatureAlerts(items).match([
    {...fish,id:999}, {...fish,zone:'144.2,319'}, {...fish,key:''}, {...blue,codex:null},
    {...blue,codex:4}, {...blue,codex:3}, {...blue,star:null}, {...blue,star:0},
  ],settings),[])
  const many=Array.from({length:40},(_,i)=>({kind:'creatures',id:String(i+10),name:'测试河鱼'+i}))
  const result=groupAlerts([...items,...many]).collect([
    ...many.map(x=>({...fish,key:x.id,id:Number(x.id)})),fish,blue,
  ],settings,home)
  assert.equal(result.count,41)
  assert.equal(result.message.lines.length,10)
  assert.ok([...result.message.lines.map(x=>x.text).join('')].length<=300)
  assert.match(result.message.lines[1].text,/^✨ 焕彩/)
  assert.equal(result.message.lines.at(-1).text,'另有 33 个目标')
  const repeated = groupAlerts(items).collect([fish,{...fish,key:'duplicate'}],settings,home)
  assert.equal(repeated.message.lines[1].text,'✨ 焕彩 · 美丽月蝶鱼（左上） ×2')
  const longNames = many.map(x=>({...x,name:'测试生物'.repeat(6)+x.id}))
  const longRows=longNames.map(x=>({...fish,key:x.id,id:Number(x.id),zone:'左侧',star:3,codex:1}))
  const long=groupAlerts(longNames).collect(longRows,settings,{...home,nick:'鱼'.repeat(16)})
  assert.ok([...long.message.lines.map(x=>x.text).join('')].length<=300)
  assert.match(long.message.lines.at(-1).text,/另有/)
  assert.ok(!Object.hasOwn(long.message,'ownerUid'))
  const lookup=groupAlerts(longNames).collect(longRows,settings,{uid:home.uid,nick:'鱼'.repeat(16)})
  assert.equal(lookup.message.ownerUid, home.uid)
  assert.ok(lookup.message.lines[0].text.endsWith('UID '+home.uid))
  assert.deepEqual(lookup.message.lines.slice(1),long.message.lines.slice(1))
  assert.ok([...lookup.message.lines.map(x=>x.text).join('')].length+15<=300)
})

function setup(t,panel,initial={...settings,enabled:false}) {
  const db = new Map(), messages = [], sends = [], banners = []
  if(initial)db.set('xingjian.toolbox.enhanced.tracking.v1.'+home.uid,JSON.stringify(initial))
  Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{
    getItem:k=>db.get(k)??null, setItem:(k,v)=>db.set(k,v),
  }})
  const scope=effectScope()
  const state=shallowReactive({account:'001234567',session:3,reads:0,schedules:0,allowed:true})
  const opts={
    account:()=>state.account, session:()=>state.session, items, panel,
    authorized:()=>state.allowed, currentAccess:()=>state.allowed,
    rejected:e=>{ if(e!=='tracking_denied')return false; state.allowed=false;return true },
    schedule:()=>state.schedules++,
    banner:async(session,message)=>{ banners.push({session,message});return 'accepted' },
    read:async()=>{ state.reads++;return [fish] },
    show:(_log,feature,message)=>messages.push({feature,message}),
    notify:async(session,message)=>sends.push({session,message}),
    notifyError:(_log,e)=>e, failure:()=> '资料未就绪',
  }
  const api=Object.create(opts)
  const frames=[]
  api.read=async(session,panel,helpOnly,collectHelp)=>{
    const helpId=frames.push({session,panel,helpOnly,collectHelp})
    const rows=await opts.read(session,panel)
    return {rows:helpOnly ? [] : rows, ...(collectHelp && {helpId})}
  }
  const track=scope.run(()=>proxyRefs(useTracking(api)))
  t.after(()=>{scope.stop();delete globalThis.localStorage})
  return {track,opts,state,messages,sends,db,banners,scope,frames}
}

const flush = () => new Promise(resolve => setImmediate(resolve))

test('增强页图鉴帮助在生物追踪上方，普通绑定可见，未获追踪权限不露出追踪或插件',async t=>{
  const {track,state}=setup(t)
  const source=readFileSync('src/components/Enhanced.vue','utf8')
  const render=compile(parse(source).descriptor.template.content)
  const stub={render:()=>null}
  const ui=(session,bound=true)=>renderToString(h({
    render, components:{UploadHistory:stub,CollectionChanges:stub},
    setup:()=>({
      track, session, access:{allowed:state.allowed}, qq:{binding:bound ? home : null,listening:true,cancel(){},cancelComparison(){}},
      panel:{available:true,settings:{}},labels:[],channels:{},isTauri:()=>true,choices:{},notices:{show(){}},
      switching:false, saving:false, resetting:false, reading:false, exporting:false, checking:false,
      canSend:false, playerReady:false, status:'', warning:'', historyUid:'',historyRevision:0,
      preview:null, panelHotkey:'',panelKeyIssue:false,cancelPrompt(){},cancel(){},toggle(){},sync(){},syncWebsite(){},
    }),
  }))
  state.allowed=false
  assert.doesNotMatch(await ui(0,false),/图鉴帮助|生物追踪|插件窗口/)
  assert.match(await ui(0),/<button[^>]*disabled[^>]*aria-checked="false"[^>]*>图鉴帮助/)
  assert.match(await ui(3),/<button class="toggle" role="switch" aria-checked="false"[^>]*>图鉴帮助/)
  track.set({help:true})
  const ordinary=await ui(3)
  assert.match(ordinary,/aria-checked="true"[^>]*>图鉴帮助/)
  assert.match(ordinary,/匹配本群登记后/)
  assert.match(ordinary,/不播报自己/)
  assert.doesNotMatch(ordinary,/生物追踪|焕彩提醒|金色提醒|插件窗口|扫描间隔|恢复追踪/)
  state.allowed=true
  assert.match(await ui(3),/>图鉴帮助[\s\S]+>生物追踪/)
})

test('图鉴帮助单独开关、存储与去重交给互助通道，旧的休眠偏好不自动发群',async t=>{
  const {track,opts,state,frames,banners,sends,messages,db}=setup(t,undefined,{...settings,enabled:false,help:true})
  const offers=[]
  opts.offer=async args=>{offers.push(args);return {ok:true,matched:1,notified:1}}
  state.allowed=false
  assert.equal(track.settings.help,false)
  state.session=0
  track.set({help:true})
  assert.equal(track.active,false)
  state.session=3
  track.set({help:true,enabled:true})
  assert.equal(track.active,false)
  track.set({help:true})
  assert.equal(track.assisting,true)
  assert.equal(track.monitoring,false)
  assert.equal(track.usesTracking,false)
  assert.equal(track.period,5000)
  assert.equal(readTracking([...db.values()][0]).help,true)
  track.set({skipSelf:true})
  await track.scan(home)
  assert.equal(frames.length,0)
  await track.scan({uid:visit.uid},true)
  await flush()
  assert.deepEqual(frames,[{session:3,panel:false,helpOnly:true,collectHelp:true}])
  assert.equal(offers[0].uid,home.uid)
  assert.equal(offers[0].ownerUid,visit.uid)
  assert.ok(!Object.hasOwn(offers[0],'starCode'))
  assert.ok(messages.every(m=>m.feature==='help'))
  assert.equal(sends.length+banners.length,0)
  state.account=visit.uid
  assert.equal(track.active,false)
  state.account=home.uid
  assert.equal(track.assisting,true)
  track.set({help:false})
  await track.scan(visit,true)
  assert.equal(frames.length,1)
  assert.equal(track.active,false)
  assert.equal(state.schedules,2)
})

test('追踪授权到期后继续图鉴帮助，撤权前的追踪帧失效，旧 Bot 拒绝互助不撤销追踪',async t=>{
  const {track,opts,state,frames,sends,banners,messages}=setup(t,undefined,{...settings,help:true})
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const pending=track.scan(home)
  state.allowed=false
  late.resolve([fish])
  await pending
  assert.equal(track.active,true)
  assert.equal(track.monitoring,false)
  const offers=[]
  opts.offer=async args=>{ offers.push(args); throw 'tracking_denied' }
  await track.scan(home)
  await flush()
  assert.ok(frames.at(-1).helpOnly)
  assert.equal(banners.length+sends.length,0)
  assert.equal(offers.length,1)
  assert.ok(messages.some(m=>m.feature==='help' && /Bot/.test(m.message)))
  track.turnOff(true)
  assert.equal(track.active,true)
  assert.equal(track.settings.enabled,false)
  state.allowed=true
  state.account=visit.uid
  track.set({enabled:true,help:true,rainbow:true})
  await track.scan(home)
  await flush()
  assert.equal(state.allowed,true)
  assert.equal(track.monitoring,true)
  assert.equal(sends.length,1)
  assert.equal(offers.length,2)
})

test('单开图鉴帮助时关闭、切换账号和失效会话都丢弃在途结果，诊断不含隐私',async t=>{
  const events=[]
  globalThis.isTauri=true
  globalThis.window={__TAURI_INTERNALS__:{async invoke(name,args){
    assert.equal(name,'journal_event')
    events.push(args)
  }}}
  t.after(()=>{delete globalThis.window;delete globalThis.isTauri})
  const {track,opts,state,messages}=setup(t)
  state.allowed=false
  track.set({help:true})
  let calls=0
  const reply=Promise.withResolvers()
  opts.offer=()=>{calls++;return reply.promise}
  const frame=Promise.withResolvers()
  opts.read=()=>frame.promise
  const pending=track.scan(home)
  track.set({help:false})
  frame.resolve([])
  await pending
  assert.equal(calls,0)
  track.set({help:true})
  await track.scan(undefined,true)
  await track.scan(home)
  state.account=visit.uid
  reply.resolve({ok:true,matched:1,notified:1})
  await flush()
  assert.equal(calls,1)
  assert.ok(!messages.some(x=>x.message.includes('位群友')))
  track.set({help:true})
  state.session=0
  await track.scan(home)
  assert.equal(calls,1)
  for(const code of ['on','off','scan','prepare','owner_missing','cancelled'])
    assert.ok(events.some(e=>e.action==='enhanced_help_'+code),code)
  assert.doesNotMatch(JSON.stringify(events),/美丽月蝶鱼|HOME1234|001234567|测试星/)
})

test('图鉴帮助独立于品质播报，按帧提交本机核实，不将识别行交给前端转发',async t=>{
  const {track,opts,sends,messages,db,frames}=setup(t)
  const offers=[]
  opts.offer=async args=>{ offers.push(args);return args.helpId===3 ? null : {ok:true,matched:1,notified:2} }
  const ordinary={...blue,key:'3/9123456789012345678/0',star:1,codex:4}
  opts.read=async()=>[ordinary,{...ordinary,key:'3/111/0'},{...ordinary,key:'3/222/0',zone:'左上'}]
  track.set({enabled:true,rainbow:false,gold:false})
  await track.scan(home)
  assert.equal(offers.length,0)
  track.set({help:true})
  assert.equal(readTracking([...db.values()][0]).help,true)
  await track.scan(home)
  await flush()
  assert.deepEqual(offers,[{session:3,uid:home.uid,ownerUid:home.uid,starCode:home.starCode,helpId:2,
    names:{1:names[0],2:names[1],3:names[2]}}])
  assert.deepEqual(frames.map(x=>[x.helpOnly,x.collectHelp]),[[false,false],[false,true]])
  assert.ok(messages.some(x=>x.feature==='help' && x.message.includes('已提醒 2 位群友')))
  opts.read=async()=>[{...ordinary,key:'3/9123456789012345678/3',zone:'右下'}]
  await track.scan()
  assert.equal(offers.length,2)
  assert.equal(messages.filter(x=>x.message.includes('位群友')).length,1)
  await track.scan({uid:visit.uid},true)
  assert.equal(offers[2].ownerUid,visit.uid)
  assert.ok(!Object.hasOwn(offers[2],'starCode'))
  assert.equal(sends.length,0)
  track.set({help:false})
  opts.read=async()=>[koi]
  await track.scan()
  assert.equal(offers.length,3)
})

test('不播报自己也约束图鉴帮助，首次提醒与品质提醒互不消费，空匹配不发群消息',async t=>{
  const {track,opts,state,sends,banners,messages}=setup(t)
  opts.read=async()=>[koi]
  const offers=[]
  opts.offer=async args=>{offers.push(args);return {ok:true,matched:0,notified:0}}
  track.set({enabled:true,help:true,skipSelf:true,gold:true})
  await track.scan(home)
  await flush()
  assert.equal(offers.length,0)
  assert.equal(sends.length,0)
  assert.ok(banners.some(x=>x.message.includes('三色锦鲤')))
  track.set({skipSelf:false})
  await track.scan()
  await flush()
  assert.equal(offers.length,1)
  assert.equal(sends.length,1)
  assert.doesNotMatch(JSON.stringify(sends),/测试星|ownerNick|图鉴帮助|图鉴进度/)
  assert.ok(!messages.some(x=>x.message.includes('位群友')))
  state.allowed=false
  await track.scan(visit,true)
  assert.equal(offers.length,2)
  assert.equal(sends.length,1)
})

test('互助不阻塞扫描，旧图迟到回执不覆盖新图，相同个体超时不自动重发',async t=>{
  const {track,opts,messages}=setup(t)
  const late=Promise.withResolvers()
  let calls=0
  opts.offer=async()=>{if(++calls===1)return late.promise;if(calls===2)throw 'timeout';return null}
  track.set({enabled:true,help:true,gold:false,rainbow:false})
  await track.scan(home)
  await track.scan(visit,true)
  assert.equal(calls,1)
  late.resolve({ok:true,matched:1,notified:1})
  await flush()
  assert.ok(!messages.some(x=>x.message.includes('位群友')))
  await track.scan()
  await track.scan()
  await flush()
  assert.equal(calls,3)
  assert.ok(messages.some(x=>x.message.includes('图鉴帮助未确认')))
})

test('临时玩家按实际登录账号判断自己，同一房主的提醒按玩家分开去重',async t=>{
  const {track,opts,sends,banners}=setup(t,undefined,null)
  opts.player=()=>visit.uid
  opts.read=async()=>[koi]
  track.set({enabled:true,skipSelf:true})
  await track.scan({uid:visit.uid})
  await flush()
  assert.equal(sends.length,0)
  assert.match(banners.at(-1).message,/三色锦鲤/)
  await track.scan({uid:home.uid},true)
  assert.equal(sends.length,1)
  track.reset()
  opts.player=()=> '001234569'
  await track.scan({uid:home.uid},true)
  await track.scan()
  assert.equal(sends.length,2)
})

test('首次群只提醒金色，本岛抑制群播报、本机显示全部且不消耗去重，拜访照常发送且只带 UID',async t=>{
  const {track,state,opts,sends,banners,db}=setup(t,undefined,null)
  assert.deepEqual(track.settings,readTracking(null))
  track.set({enabled:true})
  track.set({skipSelf:true})
  opts.read=async()=>[fish,koi,blue,koi]
  await track.scan(home)
  await track.scan()
  await flush()
  assert.deepEqual(banners,[{session:3,message:'焕彩 · 美丽月蝶鱼（左上）\n金色 / 新图鉴 · 三色锦鲤（右下）\n可升星 · 青鳉 1→3 星（中间）'}])
  assert.equal(sends.length,0)
  assert.equal(readTracking([...db.values()][0]).skipSelf,true)
  await track.scan({uid:visit.uid,nick:home.nick},true)
  assert.equal(sends.length,1)
  assert.equal(sends[0].message.lines[0].text,'UID '+visit.uid)
  assert.equal(sends[0].message.ownerUid,visit.uid)
  assert.doesNotMatch(JSON.stringify(sends),/测试星|HOME1234|房主|焕彩|图鉴/)
  await track.scan(home,true)
  assert.equal(sends.length,1)
  track.set({skipSelf:false})
  await track.scan()
  assert.equal(sends.length,2)
  assert.equal(sends[1].message.lines[0].text,'UID 001234567 · 星空码 HOME1234')
  track.set({skipSelf:true})
  await track.scan()
  track.set({skipSelf:false})
  await track.scan()
  assert.equal(sends.length,2)
  track.set({skipSelf:true})
  state.account=visit.uid
  assert.equal(track.settings.skipSelf,false)
  state.account=home.uid
  assert.equal(track.settings.skipSelf,true)
})

test('旧版图鉴群设置失效，纯图鉴只在本机出现，切换群提醒不清空本机或提前去重',async t=>{
  for (const journal of [false,true]) {
    const {track,opts,banners,sends,db}=setup(t,undefined,{...settings,gold:true,journal})
    opts.read=async()=>[blue,{...blue,key:'new',codex:0,zone:'左侧'}]
    await track.scan(home)
    await flush()
    assert.equal(banners.at(-1).message,'新图鉴 · 青鳉（左侧）\n可升星 · 青鳉 1→3 星（中间）')
    assert.deepEqual(sends,[])
    track.set({rainbow:false})
    track.set({gold:false})
    assert.ok(!Object.hasOwn(JSON.parse([...db.values()][0]),'journal'))
    opts.read=async()=>[{...fish,codex:1},koi]
    await track.scan()
    await flush()
    assert.deepEqual(banners.slice(1).map(x=>x.message),['焕彩 / 可升星 · 美丽月蝶鱼 1→3 星（左上）\n金色 / 新图鉴 · 三色锦鲤（右下）'])
    assert.deepEqual(sends,[])
    track.set({gold:true})
    await track.scan()
    await flush()
    assert.equal(banners.length,2)
    assert.equal(sends.length,1)
    assert.equal(sends[0].message.lines[1].text,'🟡 金色 · 三色锦鲤（右下）')
  }
})

test('常驻目标按类型排序，同种同区域合并，超出部分汇总且不带用户信息',()=>{
  const alerts=creatureAlerts(items)
  const row={...fish,key:'extra'}
  const hits=alerts.match([blue,koi,fish,fish,row],settings)
  assert.equal(targetBanner(hits),'焕彩 · 美丽月蝶鱼（左上） ×2\n金色 / 新图鉴 · 三色锦鲤（右下）\n可升星 · 青鳉 1→3 星（中间）')
  const all=alerts.match([fish,koi,blue,{...row,zone:'右下'},{...row,zone:'下方',key:'another'}],settings)
  assert.match(targetBanner(all),/另有 2 个目标$/)
  assert.equal(targetBanner([]),'')
  assert.equal(alerts.collect(hits,home).count,2)
  assert.equal(alerts.collect(hits,home),undefined)
  assert.match(targetBanner(hits),/美丽月蝶鱼/)
})

test('常驻位置随移动更新，发群失败不丢目标；消失、停用、撤权和切图都清空',async t=>{
  const {track,state,opts,banners,sends,scope}=setup(t)
  track.set({enabled:true})
  opts.notify=async(_,msg)=>{sends.push(msg);throw 'rate_limited'}
  await track.scan(home)
  await flush()
  assert.match(banners.at(-1).message,/左上/)
  opts.read=async()=>[{...fish,zone:'右侧'}]
  await track.scan()
  await track.scan()
  await flush()
  assert.deepEqual(banners.map(x=>x.message),['焕彩 · 美丽月蝶鱼（左上）','焕彩 · 美丽月蝶鱼（右侧）'])
  assert.equal(sends.length,1)
  opts.read=async()=>[]
  await track.scan()
  await flush()
  assert.equal(banners.at(-1).message,'')
  opts.read=async()=>[fish]
  async function cleared(stop) {
    await track.scan(home)
    await flush()
    assert.ok(banners.at(-1).message)
    await stop()
    await flush()
    assert.equal(banners.at(-1).message,'')
  }
  await cleared(()=>track.leaveWorld(()=>{}))
  await cleared(()=>track.set({enabled:false}))
  track.set({enabled:true})
  await cleared(()=>{state.allowed=false})
  state.allowed=true
  await cleared(()=>{state.session=0})
  state.session=4
  await cleared(()=>scope.stop())
})

test('同图临时失败保留常驻目标，恢复取消计时，连续失败满三秒清空',async t=>{
  t.mock.timers.enable({apis:['setTimeout']})
  const {track,opts,banners,sends}=setup(t)
  const original=opts.read
  track.set({enabled:true})
  await track.scan(home)
  await flush()
  opts.read=async()=>{throw 'changed'}
  await track.scan()
  t.mock.timers.tick(2200)
  opts.read=original
  await track.scan()
  t.mock.timers.tick(1000)
  await flush()
  assert.equal(banners.length,1)
  opts.read=async()=>{throw 'incomplete'}
  await track.scan()
  t.mock.timers.tick(2500)
  await track.scan()
  t.mock.timers.tick(499)
  await flush()
  assert.equal(banners.length,1)
  t.mock.timers.tick(1)
  await flush()
  assert.equal(banners.at(-1).message,'')
  opts.read=original
  await track.scan()
  await flush()
  assert.equal(banners.at(-1).message,banners[0].message)
  assert.equal(sends.length,1)
})

test('常驻更新失败可重试，未完成回执不能覆盖清空，不写入名称和房主资料',async t=>{
  const events=[]
  globalThis.isTauri=true
  globalThis.window={__TAURI_INTERNALS__:{async invoke(name,args){
    assert.equal(name,'journal_event')
    events.push(args.action)
  }}}
  t.after(()=>{delete globalThis.window;delete globalThis.isTauri})
  const {track,opts,sends,banners}=setup(t)
  const first=Promise.withResolvers()
  opts.banner=async(_,text)=>{
    banners.push(text)
    if (banners.length===1) throw 'unavailable'
    return text ? first.promise : 'accepted'
  }
  track.set({enabled:true})
  track.set({skipSelf:true})
  await track.scan(home)
  await flush()
  await track.scan()
  await flush()
  assert.equal(banners.length,2)
  track.reset()
  first.resolve('accepted')
  await flush()
  assert.equal(banners.at(-1),'')
  assert.equal(sends.length,0)
  for(const reason of ['skip_self_on','self_skipped','banner_failed','banner_set','banner_clear'])
    assert.ok(events.includes('enhanced_track_'+reason),reason)
  assert.doesNotMatch(JSON.stringify(events),/美丽月蝶鱼|测试星|HOME1234|001234567/)
})

test('插件窗口可独立运行，共享同一帧，群提醒按原周期处理，切图立即刷新',async t=>{
  let now=0
  t.mock.method(performance,'now',()=>now)
  const frames=[]
  const panel=shallowReactive({ open:true,settings:{interval:0.5},
    wait:async()=>frames.push('clear'), ready:()=>frames.push('ready') })
  const {track,opts,state,sends}=setup(t,panel)
  opts.read=async(_session,draw)=>{
    state.reads++
    frames.push(draw?'map':'plain')
    return [{...fish,key:String(state.reads)}]
  }
  assert.equal(track.active,true)
  assert.equal(track.monitoring,false)
  assert.equal(track.period,500)
  await track.scan(home)
  assert.equal(sends.length,0)
  track.set({enabled:true})
  await track.scan()
  for(now=500;now<5000;now+=500)await track.scan()
  assert.equal(sends.length,1)
  await track.scan()
  assert.equal(sends.length,2)
  assert.equal(state.reads,12)
  now+=500
  await track.scan(visit,true)
  assert.deepEqual(frames.slice(-3),['clear','map','ready'])
  assert.equal(sends.length,3)
  track.set({enabled:false})
  await track.scan()
  assert.equal(state.reads,14)
  assert.equal(sends.length,3)
  panel.open=false
  await track.scan()
  assert.equal(state.reads,14)
  track.set({enabled:true,interval:8})
  assert.equal(track.period,8000)
  await track.scan(home)
  assert.equal(frames.at(-1),'plain')
  assert.equal(sends.length,4)
})

test('插件窗口单独启用时，身份缺失或读取失败清除旧帧，不通知群，失去授权停止',async t=>{
  const frames=[]
  const panel={open:true,settings:{interval:1.2},wait:async()=>frames.push('clear'),ready:()=>frames.push('ready')}
  const {track,opts,state,sends,messages}=setup(t,panel)
  await track.scan(home)
  await track.scan(undefined,true)
  opts.read=async()=>{throw 'loading'}
  await track.scan(home)
  assert.equal(track.hasWorld(),false)
  assert.deepEqual(frames,['ready','clear','clear'])
  state.allowed=false
  assert.equal(track.active,false)
  opts.read=async()=>{throw Error('不应读取')}
  await track.scan(home)
  assert.equal(frames.length,3)
  assert.equal(sends.length,0)
  assert.ok(messages.length && messages.every(m=>m.feature==='panel'))
})

test('设置变更只取消在途提醒，已投递的同图成功帧仍取消旧帧过期计时',async t=>{
  const frames=[]
  const panel={open:true,settings:{interval:.5},hold(){frames.push('hold');return true},
    async wait(){frames.push('clear')},ready(){frames.push('ready')}}
  const {track,opts,sends}=setup(t,panel)
  track.set({enabled:true})
  opts.read=async()=>{throw 'changed'}
  await track.scan(home)
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const pending=track.scan()
  track.set({enabled:false})
  late.resolve([fish])
  await pending
  assert.deepEqual(frames,['hold','ready'])
  assert.equal(sends.length,0)
})

test('窗口刷新和提醒周期不能整除时按各自的期限唤醒，关闭窗口不推迟下一次提醒',async t=>{
  let now=0, timer
  const old=globalThis.window
  t.after(()=>{globalThis.window=old})
  globalThis.window={setTimeout(fn,delay){
    assert.equal(timer,undefined)
    timer={fn,delay}
    return 1
  }}
  t.mock.method(globalThis,'clearTimeout',id=>{if(id===1)timer=undefined})
  t.mock.method(Date,'now',()=>now)
  t.mock.method(performance,'now',()=>now)
  const panel=shallowReactive({open:true,settings:{interval:4},ready(){},async wait(){}})
  const {track,opts}=setup(t,panel)
  const reads=[], notifications=[]
  opts.read=async(_,map)=>{reads.push([now,map]);return [{...fish,key:String(now)}]}
  opts.notify=async()=>{notifications.push(now)}
  track.set({enabled:true})
  const schedule=marketSchedule(async()=>true,async()=>{await track.scan(home);return true},
    ()=>false,()=>{},()=>track.period,track.scan,track.alignScan)
  async function advance(delay) {
    assert.equal(timer.delay,delay)
    const {fn}=timer
    timer=undefined
    now+=delay
    await fn()
  }
  schedule.start(0)
  await advance(0)
  await advance(4000)
  await advance(1000)
  await advance(4000)
  panel.open=false
  schedule.retime()
  await advance(1000)
  await advance(5000)
  schedule.stop()
  assert.deepEqual(reads,[[0,true],[4000,true],[5000,true],[9000,true],[10000,false],[15000,false]])
  assert.deepEqual(notifications,[0,5000,10000,15000])
})

test('同周期的轻微探测延迟合并为一帧，提醒读取失败不会触发零间隔循环',async t=>{
  let now=0
  t.mock.method(performance,'now',()=>now)
  const panel={open:true,settings:{interval:.5},ready(){},async wait(){}}
  const {track,opts}=setup(t,panel)
  track.set({enabled:true})
  await track.scan(home)
  now=4497
  assert.equal(track.alignScan(500),503)
  now=5000
  opts.read=async()=>{throw 'loading'}
  await track.scan()
  assert.equal(track.alignScan(500),500)
})

test('过图失败重复去重，重试核实房主后清除等待状态，保留其后的扫描错误',async t=>{
  const panel={open:true,settings:{interval:.5},ready(){},async wait(){}}
  const {track,opts,messages}=setup(t,panel)
  const waiting=()=>track.waitingForWorld(()=>{},'等待游戏加载')
  waiting()
  waiting()
  assert.equal(track.status,'等待游戏加载')
  assert.equal(messages.length,1)
  assert.equal(messages[0].feature,'panel')
  await track.scan(visit)
  assert.equal(track.status,'')
  waiting()
  opts.read=async()=>{throw 'layout'}
  await track.scan(home)
  assert.equal(track.status,'扫描未完成 · 资料未就绪')
  opts.read=async()=>[]
  await track.scan()
  assert.equal(track.status,'')
})

test('同图 changed 不清空，默认周期重试，首个成功帧补查提醒，未确认的消息不重发',async t=>{
  let now=0
  t.mock.method(performance,'now',()=>now)
  const events=[], frames=[], notifications=[]
  globalThis.isTauri=true
  globalThis.window={__TAURI_INTERNALS__:{async invoke(name,args){
    assert.equal(name,'journal_event')
    events.push(args.action)
  }}}
  t.after(()=>{delete globalThis.window;delete globalThis.isTauri})
  const panel=shallowReactive({open:true,settings:{interval:.5},hold(){frames.push('hold');return true},
    async wait(){frames.push('clear')},ready(){frames.push('ready')}})
  const {track,opts,messages}=setup(t,panel)
  track.set({enabled:true})
  opts.read=async()=>[]
  await track.scan(home)
  messages.length=0
  opts.read=async()=>{throw 'changed'}
  now=5000
  await track.scan()
  assert.equal(track.alignScan(500),500)
  assert.equal(track.alignScan(-500),200)
  now=5500
  await track.scan()
  assert.deepEqual(frames,['ready','hold','hold'])
  assert.equal(messages.length,0)
  opts.notify=async(_,message)=>{notifications.push(message);throw 'send_timeout'}
  opts.read=async()=>[fish]
  now=6000
  await track.scan()
  await new Promise(resolve=>setImmediate(resolve))
  assert.equal(notifications.length,1)
  assert.match(track.status,/未确认/)
  now=6500
  await track.scan()
  now=11000
  await track.scan()
  assert.equal(notifications.length,1)
  assert.equal(events.filter(e=>e==='enhanced_track_deferred').length,1)
  assert.equal(events.filter(e=>e==='enhanced_track_resumed').length,1)
  opts.read=async()=>{throw 'incomplete'}
  panel.settings={interval:60}
  await track.scan()
  assert.equal(track.alignScan(5000),1000)
  assert.equal(track.retryDelay(90000),1000)
  panel.open=false
  assert.equal(track.retryDelay(90000),90000)
})

test('整轮读取失败只在已核实的同图暂留，切图、身份不明和过时结果立即失效',async t=>{
  const frames=[],log=()=>{}
  const panel={open:true,settings:{interval:.5},hold(){frames.push('hold');return true},
    async wait(){frames.push('clear')},ready(){frames.push('ready')}}
  const {track,opts,sends}=setup(t,panel)
  opts.read=async()=>[]
  await track.scan(home)
  for(const code of ['busy','timeout','changed','incomplete']) {
    await track.worldFailed(log,code,'重试',true)
    assert.equal(frames.at(-1),'hold')
    assert.equal(track.hasWorld(),true)
  }
  for(const [code,verified] of [['changed',false],['profile',true],['world',true],['loading',true]]) {
    await track.worldFailed(log,code,'等候',verified)
    assert.equal(frames.at(-1),'clear')
    assert.equal(track.hasWorld(),false)
    await track.scan(home)
    assert.equal(track.status,'')
  }
  track.set({enabled:true})
  const late=Promise.withResolvers()
  opts.read=()=>late.promise
  const pending=track.scan()
  await track.scan(visit,true)
  assert.equal(frames.at(-1),'clear')
  late.resolve([fish])
  await pending
  assert.equal(sends.length,0)
  assert.equal(frames.at(-1),'clear')
  opts.read=async()=>[fish]
  await track.scan()
  assert.equal(sends.length,1)
  assert.equal(sends[0].message.lines[0].text,'UID 001234568 · 星空码 AWAY1234')
})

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

test('开启及切图即时扫描，同一地图去重，群提醒关闭仍保留本机追踪，换账号默认关',async t=>{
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
  track.set({rainbow:false})
  assert.equal(track.active,true)
  await track.scan()
  assert.equal(state.reads,5)
  assert.equal(sends.length,2)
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
  track.set({enabled:true,rainbow:true})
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
  track.set({rainbow:false})
  track.set({gold:true})
  assert.equal(track.active,true)
  assert.equal(state.schedules,1)
  assert.equal(readTracking([...db.values()][0]).gold,true)
  assert.ok(messages.some(m=>m.message==='金色提醒（群）已开启'))
  opts.read=async()=>[koi]
  await track.scan(home)
  assert.equal(sends.length,1)
  assert.equal(sends[0].message.lines[1].text,'🟡 金色 · 三色锦鲤（右下）')
  await track.scan(home,true)
  assert.equal(sends.length,1)
  await track.scan({uid:visit.uid,nick:''},true)
  assert.equal(sends[1].message.lines[0].text,'UID 001234568')
  await track.scan(undefined,true)
  await track.scan()
  assert.equal(messages.filter(m=>m.message.includes('未确认房主')).length,1)
  track.set({gold:false})
  assert.equal(track.active,true)
  assert.match(track.status,/仅在本机提醒/)
  await track.scan(home)
  assert.equal(sends.length,2)
  assert.ok(messages.some(m=>m.message.startsWith('金色提醒（群）已关闭')))
  assert.equal(readTracking([...db.values()][0]).gold,false)
  for(const step of ['gold_on','owner_uid','owner_code','gold_hit','owner_missing','gold_off','individual_seen','map_changed','skipped'])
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
  assert.ok(sends.slice(2).every(x=>x.message.lines[0].text==='UID 001234567'))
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
  assert.equal(sends[4].message.lines[0].text,'UID 001234568 · 星空码 AWAY1234')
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
  assert.equal(sends[0].message.lines[0].text,'UID 001234567')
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
  opts.read=async()=>[{...fish,key:'another'}]
  await track.scan()
  assert.equal(calls,2)
  opts.read=async()=>{throw 'layout'}
  await track.scan()
  await track.scan()
  assert.equal(messages.filter(m=>m.message.includes('未就绪')).length,1)
  assert.ok(!messages.some(m=>m.message.includes('已发送')))
})
