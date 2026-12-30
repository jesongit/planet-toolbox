import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { compile, h } from 'vue'
import { parse } from 'vue/compiler-sfc'
import { renderToString } from 'vue/server-renderer'
import { items } from '../src/model.ts'
import { marketItem } from '../src/market-directory.ts'
import { uploads, relayMarket, receiptsKey, history } from '../src/enhanced-market.ts'
import { recordUpload, readUploads, uploadStatus, uploadReason, uploadLabels, uploadTime } from '../src/upload-history.ts'

const now = 1800000000000, playerUid = '001234567'
const wood = { key:'slot-secret', itemId:30113, state:1, price:5, quantity:10, shiny:false }
const world = {
  playerUid, visiting:true, profile:{ uid:'987654321', nick:'房主测试', starCode:'TEST0001' },
  prices:[[120027,6],[120054,12],[120054,19]], goods:[[1515,220],[2000050,10],[60796,140],[60796,140]],
  slots:[wood,{ ...wood, key:'fish', itemId:43018, quantity:1, price:96, shiny:true }],
}
const ok = { ids:['receipt-secret'] }
const owner = { uid:world.profile.uid, nick:world.profile.nick }
const confirmed = { ids:[], ownerUid:owner.uid, starCode:'ABC01234' }
function setup(t) {
  const db = new Map(), events = []
  const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  Object.defineProperty(globalThis,'localStorage',{ configurable:true, value:{
    getItem:key => db.get(key) ?? null, setItem:(key, value) => db.set(key, value),
  }})
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'localStorage', original)
    else delete globalThis.localStorage
  })
  const cache = () => history(localStorage.getItem(receiptsKey),now)
  const plan = (source = world, settings) => uploads(source,items,marketItem,now,cache(),settings)
  const run = (send, source = world, settings) => {
    const {todo} = plan(source, settings)
    return relayMarket(cache(), todo, send, replies => recordUpload(source, now, todo, replies, marketItem, e => events.push(e)))
  }
  return { db, events, plan, run, cache }
}

test('按实际提交记录商品和分批回执，保持本机账号隔离，未提交及无变化不记', async t => {
  const {events, run, plan, cache} = setup(t)
  const replies = [ok,ok,ok,{error:'timeout'}]
  await run(async () => {
    assert.equal(cache().sent.length,4)
    assert.equal(plan().todo.length,0)
    assert.deepEqual(readUploads(playerUid),[])
    return replies
  })
  assert.deepEqual(readUploads(playerUid),[{ at:now, visiting:true, owner, parts:[
    {channel:'crops',result:'confirmed',rows:[{name:'水稻',price:6}]},
    {channel:'shop',result:'confirmed',rows:[{name:'红白波点短袜'}]},
    {channel:'consignments',result:'confirmed',rows:[{name:'龙血树木',price:5,quantity:10,shiny:false}]},
    {channel:'consignments',result:'timeout',rows:[{name:'心鸟蛤',price:96,quantity:1,shiny:true}]},
  ]}])
  assert.deepEqual(readUploads(world.profile.uid),[])
  assert.throws(() => readUploads(''))
  await run(() => assert.fail('不应重复上传'))
  assert.deepEqual(events,['enhanced_history_owner_uid','enhanced_history_saved'])
  const sold = { ...world, slots:[{...wood,state:2,quantity:0}] }
  const {body} = plan(sold)
  assert.deepEqual(body.parts,[{ channel:'sold',period:cache().day,id:ok.ids[0] }])
  await run(async () => [confirmed], sold)
  const rows = readUploads(playerUid)
  assert.equal(rows.length,2)
  assert.deepEqual(rows[0].parts,[{channel:'sold', result:'confirmed', rows:[{name:'龙血树木'}]}])
  assert.deepEqual(rows[0].owner,owner)
  assert.doesNotMatch(JSON.stringify(rows), /secret|ABC01234|TEST0001|001234567|映央大圆桌|菠萝|肉/)
})

test('只有常驻商品时不调用上传、不写回执和明细，既有历史原样保留', async t => {
  const {db,run,events} = setup(t)
  const key = 'xingjian.toolbox.upload-history.v1.' + playerUid
  const old = [{at:now-1,visiting:true,parts:[{channel:'shop',result:'confirmed',rows:[{name:'肉'}]}]}]
  db.set(key,JSON.stringify(old))
  await run(()=>assert.fail('不应发送空清单'),{...world,goods:[[2000050,10],[2000051,10]]},{shop:true})
  assert.deepEqual(readUploads(playerUid),old)
  assert.equal(db.has(receiptsKey),false)
  assert.deepEqual(events,[])
})

test('拜访只展示同次确认的房主星空码，旧版、缺码、错人、冲突与失败分项不串码', async t => {
  const {run, db, events, plan} = setup(t)
  const named = {...owner, starCode:confirmed.starCode}
  for (const [replies,expected] of [
    [[ok,{...confirmed,extra:'private-info'}], named],
    [[confirmed,confirmed], named],
    [[{error:'timeout'},confirmed], named],
    [[ok,ok],owner],
    [[ok,{...confirmed,ownerUid:playerUid}],owner],
    [[ok,{...confirmed,ownerUid:undefined}],owner],
    [[ok,{...confirmed,starCode:'lower123'}],owner],
    [[ok,{...confirmed,starCode:12345678}],owner],
    [[confirmed,{...confirmed,starCode:'DIFF0001'}],owner],
    [[ok,{...confirmed,error:'invalid'}],owner],
  ]) {
    db.clear()
    await run(async () => replies)
    const [row] = readUploads(playerUid)
    assert.deepEqual(row.owner, expected)
    assert.doesNotMatch(JSON.stringify(row), /TEST0001|private-info|secret/)
    assert.doesNotMatch(db.get(receiptsKey), /ABC01234|房主测试|TEST0001|private-info/)
    if (!replies[1].error) {
      assert.equal(row.parts[1].result,'confirmed')
      assert.equal(plan().todo.some(t=>t.request.channel==='shop'),false)
    }
  }
  assert.ok(events.includes('enhanced_history_owner_code'))
  assert.doesNotMatch(JSON.stringify(events), /ABC01234|房主测试|987654321|001234567|private-info/)
})

test('保留没有名片的旧记录，不从下一次上传回填，异常资料不阻止记录上传结果', async t => {
  const {run, db, events} = setup(t)
  const key = 'xingjian.toolbox.upload-history.v1.' + playerUid
  const old = {at:now-1,visiting:true,parts:[{channel:'shop',result:'confirmed',rows:[{name:'旧商品'}]}]}
  db.set(key,JSON.stringify([old]))
  await run(async () => [confirmed],world,{shop:true})
  await run(async () => [confirmed],{...world,profile:{...owner,nick:'异常\n昵称'}},{crops:true})
  const rows = readUploads(playerUid)
  assert.equal(rows[0].owner,undefined)
  assert.equal(rows[0].parts[0].result,'confirmed')
  assert.equal(rows[1].owner.starCode,confirmed.starCode)
  assert.deepEqual(rows[2],old)
  assert.ok(events.includes('enhanced_history_owner_missing'))
  db.set(key,JSON.stringify([{...old,owner:{...owner,uid:playerUid}}]))
  assert.throws(()=>readUploads(playerUid))
})

test('按北京时间显示月日时分秒和房主昵称，UID 与星空码仅在展开区展示，缺失的字段隐藏', async () => {
  const render = compile(parse(readFileSync('src/components/UploadHistory.vue','utf8')).descriptor.template.content)
  const at = Date.parse('2026-02-02T16:01:09Z')
  const ui = (owner,visiting=true) => {
    const rows = [{at,owner,visiting,summary:'已确认',parts:[{channel:'shop',result:'confirmed',rows:[{name:'肉'}]}]}]
    return renderToString(h({render,setup:()=>({
      uid:playerUid,dialog:null,error:false,query:'',channel:'',records:rows,matches:rows,open(){},
      uploadTime,uploadStatus,uploadReason,uploadLabels,
    })}))
  }
  const visit = await ui({...owner,starCode:confirmed.starCode})
  const summary = visit.match(/<summary>.*?<\/summary>/s)[0]
  assert.match(summary,/2月3日 00:01:09.*拜访.*房主测试/s)
  assert.doesNotMatch(summary,/2026|UID|987654321|星空码|ABC01234/)
  assert.doesNotMatch(visit,/<details[^>]* open/)
  assert.match(visit,/<\/summary>.*UID.*987654321.*星空码.*ABC01234.*肉/s)
  assert.doesNotMatch(await ui(owner),/星空码/)
  assert.match(await ui({...owner,uid:playerUid},false),/本岛.*房主测试.*001234567/s)
  assert.doesNotMatch(await ui(undefined),/UID|星空码|房主测试|未记录|未获取/)
})

test('缺失或畸形回执待核对，明确拒绝按原规则处理，错误原文不落盘', async t => {
  const {run, plan, events} = setup(t)
  await run(async () => [{error:'conflict'}, {ids:[null]}, {error:'private-info'}])
  const [{parts}] = readUploads(playerUid)
  assert.deepEqual(parts.map(p => uploadStatus(p.result)), ['失败','待核对','失败','待核对'])
  assert.match(uploadReason(parts[0].result), /不同报价/)
  assert.deepEqual(plan().todo.map(p => p.request.channel), ['crops','consignments'])
  assert.doesNotMatch(JSON.stringify([events,parts]), /private-info/)
})

test('整轮超时或结果不明时不自动重发，未开启的类别不记', async t => {
  const {run,plan,db} = setup(t)
  for (const reason of ['timeout','unknown','network']) {
    db.clear()
    const settings = { crops:false,shop:true,consignments:false }
    await assert.rejects(run(async () => { throw reason }, world, settings), e => e === reason)
    const [{parts}] = readUploads(playerUid)
    assert.equal(parts.length,1)
    assert.equal(parts[0].channel,'shop')
    assert.equal(uploadStatus(parts[0].result), reason === 'network' ? '失败' : '待核对')
    assert.equal(plan(world, settings).todo.length, reason === 'network' ? 1 : 0)
  }
})

test('同名寄售分批核对，按实际货位数量和单价还原，切换账号和换日不串记录', async t => {
  const {run,plan,db} = setup(t)
  const slots = Array.from({length:31}, (_,i) => ({...wood,key:'rack-'+i,quantity:i+1,price:100+i}))
  const source = {...world,slots,prices:null,goods:[]}
  await run(async () => [{ids:slots.slice(0,30).map(s=>s.key)}, {error:'invalid'}],source)
  const [{parts}] = readUploads(playerUid)
  assert.deepEqual(parts.map(p=>[p.rows.length,p.result]),[[30,'confirmed'],[1,'invalid']])
  assert.deepEqual(parts[1].rows,[{name:'龙血树木',price:130,quantity:31,shiny:false}])
  assert.equal(plan(source).todo[0].keys.length,1)
  assert.equal(history(db.get(receiptsKey),now+86400000).sent.length,0)
  const other = {...world,playerUid:'001234568',visiting:false,profile:{...world.profile,uid:'001234568'}}
  await run(async () => [ok],other,{shop:true})
  assert.equal(readUploads(other.playerUid)[0].visiting,false)
  assert.deepEqual(readUploads(other.playerUid)[0].owner,other.profile)
  assert.deepEqual(readUploads(playerUid),[{ at:now, visiting:true, owner, parts }])
})

test('记录写入失败或损坏时保留原始数据，不影响已确认结果和防重回执', async t => {
  const {run, plan, db, events} = setup(t)
  const key = 'xingjian.toolbox.upload-history.v1.' + playerUid
  db.set(key,'broken')
  assert.throws(() => readUploads(playerUid))
  assert.deepEqual(await run(async () => [ok,ok,ok,ok]), [ok,ok,ok,ok])
  assert.equal(db.get(key),'broken')
  assert.deepEqual(events,['enhanced_history_read_failed'])
  assert.equal(plan().todo.length,0)
  db.delete(key)
  localStorage.setItem = (k,v) => {
    if (k === key) throw Error('storage full')
    db.set(k,v)
  }
  const changed = {...world,goods:[[1515,440]]}
  assert.deepEqual(await run(async () => [ok],changed),[ok])
  assert.equal(events.at(-1),'enhanced_history_write_failed')
  assert.equal(plan(changed).todo.length,0)
  localStorage.setItem = () => { throw Error() }
  await assert.rejects(run(() => assert.fail('待核对记录保存失败应阻止发送'),{...world,prices:[[120027,16]]}),e=>e==='storage')
  assert.equal(events.length,2)
})

test('最终回执无法写入时仍保留待核对保护，明细按实际回执显示', async t => {
  const {run,plan,db} = setup(t)
  let writes = 0
  localStorage.setItem = (k,v) => {
    if (k === receiptsKey && ++writes === 2) throw Error('quota')
    db.set(k,v)
  }
  await assert.rejects(run(async () => [ok],world,{shop:true}), e=>e==='storage')
  assert.equal(plan(world,{shop:true}).todo.length,0)
  assert.equal(readUploads(playerUid)[0].parts[0].result,'confirmed')
})

test('仅保留最近 100 次，容量不足时按整次淘汰', t => {
  const {plan,events,db} = setup(t)
  const {todo} = plan(world, {shop:true})
  const save = (i, lookup = marketItem) => recordUpload(world,now+i,todo,[ok],lookup,e=>events.push(e))
  for (let i=0; i<=100; i++) assert.ok(save(i))
  const rows = readUploads(playerUid)
  assert.equal(rows.length,100)
  assert.equal(rows[0].at,now+100)
  assert.equal(rows.at(-1).at,now+1)
  for (let i=1; i<=2; i++) assert.ok(save(i*86400000,()=>({name:'星'.repeat(70000)})))
  assert.equal(readUploads(playerUid).length,1)
  assert.equal(readUploads(playerUid)[0].at,now+2*86400000)
  assert.ok([...db.values()][0].length <= 128 * 1024)
})
