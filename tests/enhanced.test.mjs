import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { syncPreview } from '../src/enhanced-sync.ts'
import { compareExtras, readExtras, forAccount } from '../src/collection-extras.ts'
import { uploads, publicationProfile, readSettings, history } from '../src/enhanced-market.ts'
import { items, journalKey } from '../src/model.ts'
import { journal } from '../src/runtime-data.ts'
import { marketItem } from '../src/market-directory.ts'

const profile = { uid:'01234', nick:'测试', starCode:'ABCD1234' }
const now = 1800000000000
const empty = () => history(null,now)
const slot = { itemId:41014, state:1, quantity:1, price:102, shiny:false, key:'1-2-3' }
const home = { visiting:false, profile, goods:[[1,10],[1,10]], prices:[[120027,6]], slots:[slot] }
const lookup = () => ({price:10})

test('收藏值与附加标记只接受明确读数，缺失保留，零分有效，编号按组去重', () => {
  const base = {score:310,outfitIds:['1','2'],groups:{titles:['2','3'],avatars:['1']}}
  const partial = compareExtras(base,{groups:{titles:['3','1','1'],'tool-skins':['6'],suites:[]}})
  assert.deepEqual(partial.next,{...base,groups:{titles:['1','2','3'],avatars:['1'],'tool-skins':['6']}})
  assert.equal(partial.count,2)
  assert.equal(partial.verified,3)
  assert.deepEqual(partial.missing,['创想卡','头像','套装'])
  assert.equal(partial.scoreChanged,false)
  assert.equal(compareExtras(base,{score:0}).next.score,0)
  assert.equal(compareExtras(base,{outfitIds:['2','1','2']}).count,0)
  assert.equal(forAccount({uid:'01',extras:base},'1'),undefined)
  for (const bad of [null,[],{score:-1},{score:0.1},{score:null},{score:'3'},{score:2**32},
      {groups:{titles:['01']}},{groups:{avatars:['4294967296']}},{groups:{'tool-skins':[4]}},
      {groups:{unknown:[]}},{groups:{titles:Array(4097).fill('1')}},{outfitIds:[]},{other:[]}])
    assert.throws(()=>readExtras(bad))
})

test('sync requires a current confirmation, updates both local records, and restores profile on write failure', async () => {
  const db = new Map()
  const key = 'xingjian.toolbox.journal.v1'
  let fail = false
  Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{
    getItem: k => db.get(k) ?? null, setItem(k,v) { if (fail && k === key) throw Error(); db.set(k,v) }
  }})
  globalThis.window = new EventTarget()
  const { useJournal } = await import('../src/components/useJournal.ts')
  const { readLocalProfile } = await import('../src/shop-publish.ts')
  const saved = { marks:{'creatures:41001':4}, fixed:['creatures:41001'], recent:[] }
  const previous = {uid:profile.uid,nick:'旧昵称',starCode:'PREV1234',recognizedNick:'旧昵称',reviewed:true}
  db.set('xingjian.toolbox.shop.profile',JSON.stringify(previous))
  db.set(key,JSON.stringify(saved))
  const state = useJournal(()=>{})
  assert.ok(await state.ready)
  const extras={score:12345,outfitIds:['1','2'],groups:{'design-cards':['101'],avatars:['5'],titles:['2'],suites:['1'],'tool-skins':['4']}}
  const preview = (source=extras) => syncPreview({profile,codex:[[41001,1000,1]],recipes:[],styles:[],achievements:[],extras:source},
    readLocalProfile(),state.marks.value,items,journal.codexAliases,journalKey,state.gameRecord.value)
  const original = preview()
  await assert.rejects(state.applyGame(original,()=>false),/预览已失效/)
  assert.deepEqual(JSON.parse(db.get(key)),saved)
  fail=true
  await assert.rejects(state.applyGame(original,()=>true),/同步保存失败/)
  assert.equal(state.gameRecord.value,undefined)
  assert.deepEqual(readLocalProfile(),previous)
  fail=false
  await state.applyGame(preview(),()=>true)
  assert.equal(readLocalProfile().uid,'01234')
  assert.equal(readLocalProfile().nick,profile.nick)
  assert.equal(readLocalProfile().starCode,profile.starCode)
  assert.equal(state.marks.value['creatures:41001'],1)
  assert.deepEqual(JSON.parse(db.get(key)).fixed,saved.fixed)
  await assert.rejects(state.applyGame(original,()=>true),/预览已失效/)
  const {readJournal}=await import('../src/components/useJournal.ts')
  assert.deepEqual(readJournal(db.get(key)).gameRecord,{uid:profile.uid,extras})
  assert.equal(preview().total,0)
  const onlyScore=preview({score:0})
  assert.equal(onlyScore.total,1)
  await state.applyGame(onlyScore,()=>true)
  await state.restore({...state.marks.value,'creatures:41003':1},true)
  assert.deepEqual(readJournal(db.get(key)).gameRecord.extras,{...extras,score:0})
  const visit = syncPreview({visiting:true,profile:{...profile,nick:'本人新昵称',starCode:'UNTRUST1'},
    codex:[],recipes:[],styles:[],achievements:[],extras:{score:12345}},
    readLocalProfile(),state.marks.value,items,journal.codexAliases,journalKey,state.gameRecord.value)
  assert.equal(visit.visiting,true)
  assert.deepEqual(visit.identity.map(row=>row.name),['昵称'])
  await state.applyGame(visit,()=>true)
  assert.equal(readLocalProfile().nick,'本人新昵称')
  assert.equal(readLocalProfile().starCode,profile.starCode)
  assert.deepEqual(readJournal(db.get(key)).gameRecord,{uid:profile.uid,extras:{...extras,score:12345}})
  assert.throws(()=>readJournal(JSON.stringify({...saved,gameRecord:{uid:profile.uid,extras:{score:'x'}}})))
  const reset = state.prepareReset(()=>true,async()=>{})
  await reset.confirm(false)
  assert.equal(readJournal(db.get(key)).gameRecord,undefined)
  assert.equal(state.gameRecord.value,undefined)
})

test('拜访时只同步本人记录，没有本机星空码也可预览，绑定 UID 不符拒绝', () => {
  const game = {visiting:true,profile:{...profile,starCode:'FOREIGN1'},codex:[],recipes:[],styles:[],achievements:[]}
  const draft = (previous,source=game) => syncPreview(source,previous,{},[],{},k=>k)
  assert.equal(draft({...profile,starCode:''}).profile.starCode,'')
  assert.equal(draft(profile).total,0)
  assert.throws(()=>draft({...profile,uid:'1234'}),e=>e==='account_mismatch')
  assert.throws(()=>draft(profile,{...game,profile:{...profile,nick:' '}}),/个人信息/)
  assert.throws(()=>draft(profile,{...game,visiting:false,profile:{...profile,starCode:''}}),/个人信息/)
})

test('临时账号本岛不携带星空码和替换权限，拜访绑定账号也不传登录身份', () => {
  const bound = '009876543'
  for (const visiting of [true,false]) {
    const world = {...home,playerUid:profile.uid,visiting,profile:{...profile,uid:visiting ? bound : profile.uid}}
    const {body} = uploads(world,items,lookup,now,empty(),readSettings(null),bound)
    assert.deepEqual(body.profile,{uid:world.profile.uid,nick:world.profile.nick})
    assert.equal(body.parts.find(p=>p.channel==='crops').confirmReplace,false)
    assert.ok(!JSON.stringify(body).includes('playerUid'))
    assert.equal(world.visiting,visiting)
  }
})

test('本岛优先用本人的星空码，缺码交给 Bot，拜访时永不传入本机残留码', () => {
  assert.deepEqual(readSettings(null), { crops:true, shop:true, consignments:true })
  assert.equal(readSettings('{"shop":false}').shop,false)
  assert.deepEqual(publicationProfile(home),profile)
  const noCode = {uid:profile.uid,nick:profile.nick}
  assert.deepEqual(publicationProfile({...home,profile:{...profile,starCode:''}}),noCode)
  assert.deepEqual(publicationProfile({...home,profile:noCode}),noCode)
  assert.throws(() => publicationProfile({...home,profile:{...profile,starCode:'invalid'}}))
  for (const visiting of [true,false]) {
    const {todo,body} = uploads({...home,visiting,slots:[{...slot,itemId:30113,price:5}]},items,lookup,now,empty())
    assert.equal(todo.length,3)
    assert.deepEqual(body.profile,visiting ? {uid:profile.uid,nick:profile.nick} : profile)
    assert.deepEqual(body.parts.map(part=>part.channel),['crops','shop','consignments'])
    assert.ok(body.parts.every(part=>!('profile' in part)))
    if (visiting) assert.ok(!JSON.stringify(body).includes(profile.starCode))
    const only = uploads(home,items,lookup,now,empty(),{shop:true,crops:false,consignments:false})
    assert.deepEqual(only.body.parts.map(part=>part.channel),['shop'])
  }
})
test('distinct gelian products in one world request, no personal stock filter, crop fruit ids resolve to seeds', () => {
  const goods = [...Array.from({length:51},(_,i)=>i+1),1,2].map(id=>[id,10])
  const cache = empty()
  const world = {...home,goods,prices:[[120027,6],[120152,38],[120054,34]]}
  const {todo,entries} = uploads(world,items,lookup,now,cache)
  assert.deepEqual(uploads({...world,goods:[[1515,220],[1590,407],[2000050,10]]},items,marketItem,now,empty()).goods,[])
  assert.deepEqual(uploads({...world,goods:[[1515,220],[1515,440]]},items,marketItem,now,empty()).goods,[1515])
  assert.deepEqual(todo.filter(x=>x.request.channel==='shop').map(x=>x.request.body.items.length),[51])
  assert.deepEqual(entries.map(x=>x.price),[6,38,34])
  assert.deepEqual(entries.map(x=>marketItem('crops',String(x.cropId))?.name),['水稻','茄子','菠萝'])
  for (const {keys} of todo) cache.sent.push(...keys.map(key=>({key,id:''})))
  assert.equal(uploads(world,items,lookup,now,cache).todo.length,0)
  assert.equal(history(JSON.stringify(cache),now+86400000).sent.length,0)
})
test('格连正常价的三色矮牵牛种子按原编号上传，去重并排除折扣', () => {
  const ids = [52074, 52077, 52080]
  const plan = goods => uploads({ ...home, goods }, items, marketItem, now, empty(), { shop: true })
  assert.deepEqual(plan(ids.map(id => [id, 1])).todo, [])
  const { body } = plan([...ids.map(id => [id, 2]), [52074, 2]])
  assert.deepEqual(body.parts[0].items, ids.map(itemId => ({ itemId, inside: true })))
})

test('格连仅排除指定的 17 种常驻商品，不影响菜价和寄售，不发送空商店分项', () => {
  const fixed = [30212,30213,120006,120025,120038,120052,120066,120094,120108,120122,120136,120150,
    2000050,2000051,2000052,75000,87000]
  const goods = fixed.map(id=>[id,marketItem('shop',String(id)).price])
  for (const visiting of [true,false]) {
    const world = {...home,visiting,goods,slots:[{...slot,itemId:30113}]}
    const plan = uploads(world,items,marketItem,now,empty())
    assert.equal(plan.skippedCommon,17)
    assert.deepEqual(plan.goods,[])
    assert.deepEqual(plan.body.parts.map(p=>p.channel),['crops','consignments'])
    assert.equal(plan.body.parts[0].entries[0].cropId,120025)
    assert.equal(plan.body.parts[1].entries[0].itemId,30113)
    assert.deepEqual(uploads(world,items,marketItem,now,empty(),{shop:true}).todo,[])
    const mixed = uploads({...world,goods:[...goods,...goods,[1515,440],[30227,2],[1515,440]]},
      items,marketItem,now,empty())
    assert.equal(mixed.skippedCommon,17)
    assert.deepEqual(mixed.goods,[1515,30227])
    assert.deepEqual(mixed.body.parts[1].items,[{itemId:1515,inside:true},{itemId:30227,inside:true}])
  }
})

test('升级兼容旧版已确认和待核对的格连清单，常驻项变化不重传，新增商品仍上传', () => {
  const cache = empty(), world = {...home,goods:[[2,10],[2000050,10],[1,10]]}
  const key = JSON.stringify([profile.uid,cache.day,[1,2,30212,75000,2000050]])
  const plan = (source,history=cache)=>uploads(source,items,lookup,now,history,{shop:true})
  for (const id of ['', 'confirmed']) {
    cache.sent = [{key,id}]
    assert.deepEqual(plan(world).todo,[])
    assert.deepEqual(cache.sent,[{key,id}])
    assert.deepEqual(plan({...world,profile:{...profile,uid:'123456789'}}).goods,[1,2])
    assert.equal(plan({...world,profile:{...profile,uid:'123456789'}}).todo.length,1)
    const [updated] = plan({...world,goods:[...world.goods,[3,10]]}).todo
    assert.deepEqual(JSON.parse(updated.keys[0]),[profile.uid,cache.day,[1,2,3]])
    assert.equal(plan(world,history(JSON.stringify(cache),now+86400000)).todo.length,1)
  }
})

test('sold 102 fish and stale zero-count slots never appear, only close an exact issued listing', () => {
  const cache = empty()
  const rack = slots => uploads({...home,goods:[],prices:null,slots},[],()=>true,now,cache).todo
  const sold = {...slot,state:2,quantity:0}
  assert.equal(rack([sold,{...slot,quantity:0},{...slot,state:0}]).length,0)
  const [live] = rack([{...slot,price:0,key:'not-priced'},slot])
  assert.equal(live.request.body.entries.length,1)
  assert.equal(live.request.body.entries[0].priceMin,102)
  cache.sent.push({key:live.keys[0],id:'issued'})
  assert.equal(rack([slot]).length,0)
  assert.equal(rack(null).length,0)
  assert.equal(rack([{...sold,key:'other'}]).length,0)
  assert.deepEqual(rack([sold]).map(x=>x.request.channel),['sold'])
})
test('寄售生物直接发布，缺失字段不造值，按批去重且普通商品独立确认', () => {
  const fish = {...slot,itemId:43018,price:96,shiny:true}
  const wood = {...slot,itemId:30113,price:5,key:'rack2',quantity:10}
  const world = {...home,goods:[],prices:[],slots:[fish,wood]}
  const cache = empty()
  const read = () => uploads(world,items,marketItem,now,cache)
  const [ordinary,creature] = read().todo
  assert.deepEqual(ordinary.request.body.entries.map(x=>x.itemId),[30113])
  assert.deepEqual(creature.request.body.entries,[{
    itemId:43018,priceMin:96,priceMax:96,shiny:true,quantityMin:1,quantityMax:1,
  }])
  cache.sent.push({key:ordinary.keys[0],id:'wood'})
  assert.deepEqual(read().todo.map(x=>x.keys),[creature.keys])
  cache.sent.push({key:creature.keys[0],id:'fish'})
  assert.equal(read().todo.length,0)
  assert.doesNotMatch(readFileSync('src/components/Enhanced.vue','utf8'),/核对上架|补填体长|SizeRequest|Measurement/)
})
test('confirmed values replace mark progress in either direction without editing the preview base', () => {
  const rows = [ ['creatures',1,4],['creatures',2,4],['furniture',3,1],['appearance',4,1],['cooking',5,4],
    ['achievements',6,3],['flowers',7,1],['other',8,1],['crops',9,1] ].map(([kind,id,max]) => ({
      kind,id:String(id),key:kind+':'+id,name:kind+id,max,...(id===6&&{targets:[10,20,30]}),...(id===5&&{productId:55}) }))
  const marks = Object.freeze({'creatures:1':4,'furniture:3':1,'other:8':1,'achievements:6':3,'crops:9':1})
  const game = { profile, codex:[[1,1000,1],[2,1000,4],[3,1001,0],[55,1004,1],[77,1005,1],[99,1006,0],[99,1006,1]],
    styles:[4],achievements:[[6,2,20,11,false]],recipes:[[5,1000,true]] }
  const result = syncPreview(game,{...profile,nick:'旧'},marks,rows,{77:'flowers:7',99:'crops:9'},k=>k)
  assert.equal(result.identity.length,1)
  assert.equal(result.cleared,1)
  assert.equal(result.lowered,2)
  assert.equal(result.skipped.length,2)
  assert.equal(result.counts.unresolved,2)
  assert.deepEqual(result.absentGroups,[])
  assert.equal(marks['creatures:1'],4)
  assert.deepEqual(result.next,{'creatures:1':1,'creatures:2':4,'appearance:4':1,'cooking:5':4,'achievements:6':1,
    'flowers:7':1,'other:8':1,'crops:9':1})
  assert.ok(items.some(x=>x.kind==='cooking'&&x.productId))
  assert.ok(Object.keys(journal.codexAliases).length>0)
  assert.equal(journalKey('creatures:1'),'creatures:1')
})

test('无记录按原因分开，冲突和已有标记始终保留，正式图鉴外仍采纳确定的解锁',()=>{
  const rows = ['furniture','appearance','achievements','furniture','appearance','cooking','cooking','cooking'].map((kind,i)=>({
    kind,key:kind+':'+i,id:String(i),name:'测试'+i,max:kind==='cooking'?4:1,
    outsideCodex:[0,3,4,5].includes(i),productId:100+i,
  }))
  const game={profile,styles:[4],codex:[[1,1003,1],[1,1003,0],[106,1004,1],[107,1004,0]],
    recipes:[[5,1000,true],[6,400,false],[7,1000,true]],achievements:[]}
  const marks={'furniture:3':1,'cooking:6':3,'cooking:7':4}
  const preview=syncPreview(game,profile,marks,rows,{},k=>k)
  assert.deepEqual(preview.counts,{verified:2,outside:1,missing:1,unresolved:4})
  assert.deepEqual(preview.next,{...marks,'appearance:4':1,'cooking:5':4})
  assert.equal(preview.cleared,0)
  assert.deepEqual(preview.absentGroups.map(x=>x.names),[['测试0'],['测试2']])
  assert.ok(preview.skippedGroups.some(g=>g.reason.includes('熟练度')))
  assert.equal(preview.skipped.length,4)
})

test('增强页使用一个面板，关闭总开关停用全部上传项，开启前可调整上传范围',()=>{
  const ui=readFileSync('src/components/Enhanced.vue','utf8')
  assert.doesNotMatch(ui,/<h2>/)
  assert.equal(ui.match(/class="panel"/g).length,1)
  assert.match(ui,/:disabled="!session \|\| switching"\s+:aria-checked="!!session && prefs\[key\]"/)
  assert.match(ui,/v-model="choices\[key\]"/)
})
