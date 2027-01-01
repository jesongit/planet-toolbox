import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { createRenderer, reactive, nextTick, effectScope } from 'vue'
import { compileScript,parse } from 'vue/compiler-sfc'
import ts from 'typescript'
import { garden } from '../src/runtime-data.ts'
import { gardenReading, gardenSnapshot, readGardenLevels, saveGardenLevels } from '../src/garden-cache.ts'
import { readTargets } from '../src/fruit-book.ts'

function component(filename,actions) {
  const file = new URL('../src/components/'+filename,import.meta.url)
  const {descriptor} = parse(readFileSync(file,'utf8'),{filename})
  const {content} = compileScript(descriptor,{id:'king'})
  const code = ts.transpile(content,{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022})
  const exports = {}, require = createRequire(file)
  new Function('require','exports',code)(name=>{
    if(name.endsWith('.vue')) return {}
    if(name==='../runtime-data') return {garden}
    if(name==='../journal-actions') return {journalTrace:()=>action=>actions.push(action)}
    return require(name.startsWith('.') ? name+'.ts' : name)
  },exports)
  return exports.default
}

test('仅格连种子不足时提示补种，重复显示不重报，Debug 不写品种或数量',async t=>{
  const actions=[], notices=[], scope=effectScope()
  t.after(()=>scope.stop())
  const plans=component('FruitPlans.vue',actions)
  const crop=garden.crops.find(c=>c.name==='卷心菜')
  const bag=new Map([...crop.forms].filter(([,form])=>form==='giant'||form==='alien').map(([id])=>[id,1]))
  const [id]=bag.keys()
  bag.delete(id)
  const props=reactive({selected:new Set([crop.kings[0].id]),visible:true,rules:{},mode:'balance',
    farm:{total:3,used:1,plants:[{id,near:[]}],bag}})
  scope.run(()=>plans.setup(props,{expose(){},emit:(_,log,text)=>notices.push(text)}))
  assert.match(notices[0],/需补格连种子/)
  assert.ok(actions.includes('enhanced_fruit_shop_seeds'))
  assert.ok(actions.includes('enhanced_fruit_field_stock'))
  assert.ok(actions.every(a=>/^enhanced_fruit_[a-z_]+$/.test(a)))
  props.visible=false
  await nextTick()
  props.visible=true
  await nextTick()
  assert.equal(notices.length,1)
  actions.length=0
  props.farm.bag.set(crop.id,1)
  await nextTick()
  assert.equal(notices.length,2)
  assert.doesNotMatch(notices[1],/需补格连种子/)
  assert.ok(!actions.includes('enhanced_fruit_shop_seeds'))
  assert.ok(!actions.includes('enhanced_fruit_harvest'))
  props.farm.bag.set(crop.kings[0].fruitId,2)
  await nextTick()
  assert.equal(actions.filter(a=>a==='enhanced_fruit_harvest').length,1)
})

test('共享培育数据核实归属，背包顺序无关，拜访不混用本岛植株',()=>{
  const data={player:'001',items:[[1,2],[2,3]],field:{tree:34,planting:8,total:90,used:1,plants:[{id:4,near:[]}]}}
  const parse=(old,d)=>gardenSnapshot(old,1,'001',gardenReading(d,'001'),40)
  const a=parse(undefined,data)
  assert.equal(parse(a,{...data,items:[...data.items].reverse()}),a)
  assert.throws(()=>gardenSnapshot(undefined,2,'001',a,40),e=>e==='account_changed')
  assert.throws(()=>gardenSnapshot(undefined,1,'002',a,40),e=>e==='account_changed')
  assert.throws(()=>parse(undefined,{...data,items:null,field:{plotsUnknown:true}}),e=>e==='incomplete')
  assert.throws(()=>parse(a,{...data,player:'1'}),e=>e==='account_changed')
  assert.throws(()=>parse(a,{...data,items:null}),e=>e==='incomplete')
  assert.throws(()=>parse(a,{...data,field:{...data.field,planting:0}}),e=>e==='incomplete')
  assert.throws(()=>parse(a,{...data,field:{...data.field,used:0}}))
  const b=parse(a,{...data,items:[[1,3],[2,3]]})
  assert.equal(b.farm.bag.get(1),3)
  assert.equal(a.farm.bag.get(1),2)
  const visit=parse(b,{...data,field:{visiting:true,tree:10,planting:8}})
  assert.equal(visit.levels.tree,undefined)
  assert.equal(visit.farm.plants.length,0)
  assert.equal(parse(visit,data).farm.plants.length,1)
})

test('自动等级按完整 UID 恢复，拜访不取房主树，空读不覆盖，完成进度与手动选择独立',async t=>{
  const db=new Map(),actions=[],king=component('FruitKing.vue',actions)
  const renderer=createRenderer({createComment:()=>({}),insert(){},remove(){}})
  let panel,app,writes=0
  globalThis.localStorage={getItem:k=>db.get(k)??null,setItem(k,v){writes++;db.set(k,v)}}
  t.after(()=>{app?.unmount();delete globalThis.localStorage})
  const key='xingjian.toolbox.fruit.v1.001.levels'
  const sample=field=>gardenSnapshot(undefined,3,'001',{bag:new Map([[42,7]]),field:{plotsUnknown:true,...field}},40)
  function mount(uid,session=0,snapshot){
    app?.unmount()
    const props=reactive({uid,session,visible:false,resetting:false,warning:'',marks:{},snapshot})
    app=renderer.createApp({setup(){
      panel=king.setup(props,{expose(){}})
      return ()=>null
    }})
    app.mount({})
    return props
  }
  const home=sample({tree:29,planting:12,plantingComplete:true})
  assert.ok(saveGardenLevels(home,40))
  assert.equal(saveGardenLevels(home,40),false)
  assert.equal(writes,1)
  assert.deepEqual(JSON.parse(db.get(key)),{tree:29,level:12,complete:true})
  assert.deepEqual(readGardenLevels('1',40),{})
  assert.equal(saveGardenLevels(sample({visiting:true,tree:40}),40),false)
  assert.ok(saveGardenLevels(sample({tree:30}),40))
  mount('001')
  assert.equal(panel.levelLabel('tree'),'上次 Lv.30')
  assert.equal(panel.levelLabel('level'),'上次 Lv.12')
  assert.equal(panel.rules.value.level,13)
  assert.equal(panel.activeFarm.value.bag.size,0)
  panel.changeRule('level',{target:{value:'6'}})
  const visit=sample({visiting:true,tree:40,planting:9})
  assert.ok(saveGardenLevels(visit,40))
  assert.deepEqual(readGardenLevels('001',40),{tree:30,level:9})
  mount('001',3,visit)
  assert.equal(panel.rules.value.level,6)
  assert.equal(panel.levelLabel('tree'),'上次 Lv.30')
  panel.changeRule('level',{target:{value:''}})
  assert.equal(panel.rules.value.level,9)
  assert.equal(panel.levelLabel('level'),'自动 Lv.9')
  mount('1')
  assert.equal(panel.activeFarm.value,undefined)
  mount('')
  assert.equal(panel.activeFarm.value,undefined)
  panel.changeRule('level',{target:{value:'5'}})
  assert.match(panel.message.value,/仅本页有效/)
  assert.equal(db.has('xingjian.toolbox.fruit.v1..rules'),false)
  db.set(key,'{"tree":999}')
  assert.throws(()=>saveGardenLevels(home,40))
  mount('001')
  assert.match(panel.levelIssue.value,/保留原记录/)
  assert.equal(db.get(key),'{"tree":999}')
  assert.ok(actions.includes('enhanced_fruit_storage'))
})

test('培育页立即使用后台数据，等在途检查，刷新保留旧图，换号撤销迟到结果',async t=>{
  const actions=[], king=component('FruitKing.vue',actions)
  const renderer=createRenderer({createComment:()=>({}),insert(){},remove(){}})
  globalThis.localStorage={getItem:()=>null}
  let app,panel,requests=0,complete
  t.after(()=>{app?.unmount();delete globalThis.localStorage})
  const sample=level=>gardenSnapshot(undefined,5,'001',{bag:new Map([[42,7]]),
    field:{tree:34,planting:level,total:90,used:0,plants:[]}},40)
  function mount(snapshot,pending=false){
    app?.unmount()
    const props=reactive({uid:'001',session:5,visible:true,resetting:false,warning:'',marks:{},snapshot,pending,
      read:()=>{requests++;return new Promise(resolve=>{complete=resolve})}})
    app=renderer.createApp({setup(){
      panel=king.setup(props,{expose(){}})
      return ()=>null
    }})
    app.mount({})
    return props
  }
  let props=mount(undefined,true)
  assert.equal(requests,0)
  props.snapshot=sample(8)
  props.pending=false
  await nextTick()
  assert.equal(panel.rules.value.level,8)
  props=mount(props.snapshot)
  assert.equal(requests,0)
  assert.equal(panel.rules.value.level,8)
  assert.ok(actions.includes('enhanced_fruit_cached'))
  const first=panel.activeFarm.value
  const refresh=panel.run(true)
  assert.equal(panel.activeFarm.value,first)
  complete(props.snapshot)
  await refresh
  assert.equal(panel.activeFarm.value,first)
  props.snapshot=sample(9)
  await nextTick()
  assert.equal(panel.rules.value.level,9)
  const late=panel.run(true)
  props.session=0
  complete(sample(10))
  await late
  assert.equal(panel.detected.value.level,undefined)
  assert.equal(panel.activeFarm.value,undefined)
  props.session=6
  props.pending=true
  await nextTick()
  assert.equal(panel.activeFarm.value,undefined)
  props.pending=false
  await nextTick()
  assert.equal(requests,3)
  complete(sample(8))
  await nextTick()
  assert.equal(panel.activeFarm.value,undefined)
})

test('自动同步仅增强可用，按账号恢复，核对本人新背包，重复、残缺或过期结果不写入',async t=>{
  const actions=[],db=new Map(),writes=[]
  const king=component('FruitKing.vue',actions)
  const renderer=createRenderer({createComment:()=>({}),insert(){},remove(){}})
  const key='xingjian.toolbox.fruit.v1.001'
  const rice=garden.crops.find(c=>c.name==='水稻').kings.find(k=>k.label==='梦幻')
  const pepper=garden.crops.find(c=>c.name==='辣椒').kings.find(k=>k.label==='梦幻')
  const extra=garden.crops.find(c=>!c.sold).kings[0]
  const sample=(id,session=5,uid='001')=>gardenSnapshot(undefined,session,uid,{
    bag:id?new Map([[id,1]]):undefined,field:{planting:8,tree:2,total:35,used:0,plants:[]}},40)
  let app,panel,fail=false
  globalThis.localStorage={
    getItem:k=>db.get(k)??null,
    setItem(k,v){if(fail)throw Error();writes.push(k);db.set(k,v)},
  }
  t.after(()=>{app?.unmount();delete globalThis.localStorage})
  function mount(uid,session,snapshot){
    app?.unmount()
    const props=reactive({uid,session,snapshot,visible:false,resetting:false,warning:'',marks:{[pepper.key]:1}})
    app=renderer.createApp({setup(){
      panel=king.setup(props,{expose(){}})
      return ()=>null
    }})
    app.mount({})
    return props
  }
  mount('001',0)
  panel.toggleAuto()
  assert.equal(panel.autoAvailable.value,false)
  assert.equal(db.size,0)
  let props=mount('001',5,sample(rice.fruitId))
  assert.equal(panel.autoActive.value,false)
  panel.change(new Set([rice.id,extra.id]))
  panel.toggleAuto()
  assert.equal(db.get(key+'.autoSync'),'1')
  assert.equal(panel.selected.value.has(rice.id),false)
  assert.equal(panel.selected.value.has(pepper.id),true)
  assert.ok(panel.selected.value.has(extra.id))
  assert.ok(actions.includes('enhanced_fruit_harvest'))
  const saved=panel.selected.value
  writes.length=0
  for (const snapshot of [sample(rice.fruitId),sample(rice.id),sample(),sample(pepper.id,6),sample(pepper.id,5,'1')]) {
    props.snapshot=snapshot
    await nextTick()
    assert.equal(panel.selected.value,saved)
  }
  assert.ok(actions.includes('enhanced_fruit_unchanged'))
  assert.ok(actions.includes('enhanced_fruit_skipped'))
  assert.deepEqual(writes,[])
  props.snapshot=sample(pepper.fruitId)
  await nextTick()
  assert.equal(panel.selected.value.has(rice.id),true)
  assert.equal(panel.selected.value.has(pepper.id),false)
  assert.deepEqual(writes,[key])
  assert.ok(JSON.parse(db.get(key)).includes(extra.id))
  props.session=0
  await nextTick()
  panel.toggleAuto()
  assert.equal(panel.autoActive.value,false)
  assert.equal(db.get(key+'.autoSync'),'1')
  mount('1',5,sample(rice.id,5,'1'))
  assert.equal(panel.autoActive.value,false)
  props=mount('001',5,sample(rice.id))
  assert.equal(panel.autoActive.value,true)
  assert.equal(panel.selected.value.has(rice.id),false)
  let complete
  props.read=()=>new Promise(resolve=>{complete=resolve})
  const late=panel.run(true)
  props.resetting=true
  complete(sample(pepper.id))
  await late
  assert.equal(panel.selected.value.has(rice.id),false)
  assert.equal(actions.at(-1),'enhanced_fruit_cancelled')
  props=mount('001',5)
  fail=true
  panel.toggleAuto()
  assert.equal(panel.autoActive.value,true)
  assert.equal(actions.at(-1),'enhanced_fruit_storage')
  fail=false
  panel.toggleAuto()
  assert.equal(db.get(key+'.autoSync'),'0')
  const manual=panel.selected.value
  props.snapshot=sample(pepper.id)
  await nextTick()
  assert.equal(panel.selected.value,manual)
  panel.toggleAuto()
  assert.equal(panel.selected.value.has(pepper.id),false)
  db.set(key+'.autoSync','invalid')
  mount('001',5,sample(rice.id))
  panel.toggleAuto()
  assert.equal(panel.autoAvailable.value,false)
  assert.equal(db.get(key+'.autoSync'),'invalid')
  assert.ok(actions.every(a=>/^enhanced_fruit_[a-z_]+$/.test(a)))
})

test('培育方案按完整账号恢复，刷新不重置，存储异常不覆盖已有选择',async t=>{
  const actions=[], db=new Map()
  const king=component('FruitKing.vue',actions)
  const renderer=createRenderer({createComment:()=>({}),insert(){},remove(){}})
  const key='xingjian.toolbox.fruit.v1.001.strategy'
  let app,panel,failRead=false,failWrite=false
  globalThis.localStorage={
    getItem(k){if(failRead && k===key) throw Error('read');return db.get(k)??null},
    setItem(k,v){if(failWrite) throw Error('write');db.set(k,v)},
  }
  t.after(()=>{app?.unmount();delete globalThis.localStorage})
  function mount(uid){
    app?.unmount()
    const props=reactive({uid,session:1,visible:false,resetting:false,warning:'',marks:{},
      read:async()=>({bag:new Map(),field:{tree:34,planting:8,total:90,used:0,plants:[]}})})
    app=renderer.createApp({setup(){
      panel=king.setup(props,{expose(){}})
      return ()=>null
    }})
    app.mount({})
    return props
  }
  mount('001')
  assert.equal(panel.strategy.value,'balance')
  assert.equal(db.size,0)
  for(const mode of ['collect','crystal','balance','fast']){
    panel.chooseStrategy(mode)
    assert.equal(db.get(key),mode)
    mount('001')
    assert.equal(panel.strategy.value,mode)
    await panel.run(true)
    assert.equal(panel.strategy.value,mode)
  }
  assert.equal(db.size,1)
  mount('1')
  assert.equal(panel.strategy.value,'balance')
  panel.chooseStrategy('crystal')
  mount('')
  panel.chooseStrategy('collect')
  assert.equal(panel.strategy.value,'collect')
  assert.equal(db.size,2)
  const props=mount('001')
  assert.equal(panel.strategy.value,'fast')
  props.resetting=true
  panel.chooseStrategy('collect')
  assert.equal(db.get(key),'fast')
  failWrite=true
  mount('001')
  panel.chooseStrategy('collect')
  assert.equal(panel.strategy.value,'collect')
  assert.match(panel.strategyIssue.value,/保存失败/)
  assert.equal(actions.at(-1),'enhanced_fruit_storage')
  failWrite=false
  failRead=true
  mount('001')
  panel.chooseStrategy('balance')
  assert.equal(db.get(key),'fast')
  assert.match(panel.strategyIssue.value,/读取失败/)
  failRead=false
  db.set(key,'constructor')
  mount('001')
  assert.equal(panel.strategy.value,'balance')
  assert.equal(db.get(key),'constructor')
  assert.ok(actions.every(a=>/^enhanced_fruit_[a-z_]+$/.test(a)))
})

test('果王选择按账号持久化，关闭增强时同步只用手账，切换或关窗丢弃迟到结果',async t=>{
  const actions = [], db = new Map()
  const king=component('FruitKing.vue',actions)
  globalThis.localStorage = { getItem:k=>db.get(k)??null,setItem:(k,v)=>db.set(k,v) }
  const renderer = createRenderer({createComment:()=>({}),insert(){},remove(){}})
  const defaults = readTargets(garden.crops,null)
  const extra = garden.crops.find(c=>!c.sold).kings[0]
  const group = garden.crops.find(c=>c.sold)
  const mark = group.kings.find(k=>k.max)
  const color = group.kings.find(k=>!k.max)
  let app,panel
  t.after(()=>{app?.unmount();delete globalThis.localStorage})
  function mount(uid,session=0,read=()=>assert.fail('未开启增强时不能读游戏')){
    app?.unmount()
    const props=reactive({uid,session,visible:false,resetting:false,warning:'',marks:{[mark.key]:1},read})
    app=renderer.createApp({setup(){
      panel=king.setup(props,{expose(){}})
      return ()=>null
    }})
    app.mount({})
    return props
  }
  mount('001')
  panel.toggle([extra])
  await panel.run(false)
  assert.equal(panel.selected.value.has(mark.id),false)
  assert.equal(panel.selected.value.has(color.id),true)
  assert.equal(panel.selected.value.has(extra.id),true)
  const first = panel.selected.value
  mount('002')
  assert.deepEqual(panel.selected.value,defaults)
  panel.change(new Set())
  mount('002')
  assert.equal(panel.selected.value.size,0)
  let finish
  const props=mount('001',1,(uid,field)=>{
    assert.equal(uid,'001')
    assert.equal(field,false)
    return new Promise(resolve=>{finish=()=>resolve({bag:new Map([[color.fruitId,1]])})})
  })
  assert.deepEqual(panel.selected.value,first)
  for (const cancel of [()=>panel.close(),()=>{props.session=2}]){
    const pending=panel.run(false)
    cancel()
    finish()
    await pending
    assert.deepEqual(panel.selected.value,first)
    assert.equal(actions.at(-1),'enhanced_fruit_cancelled')
    assert.ok(!actions.includes('enhanced_fruit_harvest'))
  }
  const pending=panel.run(false)
  finish()
  await pending
  assert.deepEqual(actions.slice(-2),['enhanced_fruit_harvest','enhanced_fruit_synced'])
  assert.equal(panel.selected.value.has(mark.id),true)
  assert.equal(panel.selected.value.has(color.id),false)
  assert.equal(panel.selected.value.has(extra.id),true)
  const after = panel.selected.value
  props.read=async()=>{throw Error('模拟读取失败')}
  await panel.run(false)
  assert.equal(actions.at(-1),'enhanced_fruit_failed')
  assert.deepEqual(panel.selected.value,after)
  mount('001')
  assert.deepEqual(panel.selected.value,after)
  assert.equal(db.size,2)
  const setRule=(name,value)=>panel.changeRule(name,{target:{value:String(value)}})
  db.set('xingjian.toolbox.fruit.v1.003.plots','18')
  const requests=[]
  const bag=new Map([[group.id,7]])
  const check=mount('003',3,async(_,field)=>{
    requests.push(field)
    return {bag,field:{visiting:true,tree:30,planting:0,total:90}}
  })
  await panel.run(true)
  assert.deepEqual(requests,[true])
  assert.equal(panel.activeFarm.value,undefined)
  assert.match(panel.missingLevels.value,/露卡树和问田/)
  assert.equal(actions.at(-1),'enhanced_fruit_need_levels')
  assert.equal(panel.applyPlots,undefined)
  assert.equal(panel.rules.value.tree,undefined)
  assert.equal(panel.rules.value.level,undefined)
  setRule('tree',8)
  assert.equal(panel.activeFarm.value,undefined)
  assert.equal(panel.landLabel.value,'耕地 50 格')
  assert.match(panel.missingLevels.value,/手动设置问田等级/)
  setRule('level',13)
  assert.equal(panel.missingLevels.value,'')
  assert.equal(panel.activeFarm.value.bag,bag)
  assert.equal(panel.activeFarm.value.total,50)
  assert.equal(actions.at(-2),'enhanced_fruit_planting')
  setRule('streak',4)
  check.session=0
  assert.equal(panel.activeFarm.value.bag.size,0)
  assert.ok(panel.activeFarm.value.marks)
  mount('003')
  assert.equal(panel.rules.value.level,13)
  assert.equal(panel.rules.value.streak,4)
  assert.equal(panel.activeFarm.value.total,50)
  setRule('tree',41)
  assert.equal(panel.activeFarm.value.total,50)
  setRule('level',14)
  assert.equal(panel.rules.value.level,13)
  setRule('level',7)
  assert.equal(panel.rules.value.streak,undefined)
  mount('004')
  assert.equal(panel.rules.value.level,undefined)
  assert.equal(panel.activeFarm.value,undefined)
  mount('004',4,async()=>({bag,field:{total:90,used:0,plants:[],planting:6}}))
  await panel.run(true)
  assert.equal(panel.activeFarm.value,undefined)
  assert.match(panel.missingLevels.value,/请设置露卡树等级/)
  setRule('tree',29)
  assert.equal(panel.activeFarm.value.total,90)
  assert.equal(panel.rules.value.level,6)
  setRule('tree','')
  assert.equal(panel.activeFarm.value,undefined)
  let home=mount('005',5,async()=>({bag,field:{tree:37,planting:0,total:90,used:63,
    fieldStock:Array(79).fill(42)}}))
  await panel.run(true)
  assert.equal(panel.rules.value.tree,37)
  assert.equal(panel.landLabel.value,'耕地 90 格')
  assert.match(panel.missingLevels.value,/设置问田/)
  assert.ok(actions.includes('enhanced_fruit_field_count'))
  setRule('level',6)
  assert.equal(panel.activeFarm.value.plants.length,79)
  setRule('level','')
  let refreshed=0
  home.read=async()=>{refreshed++;return {bag,field:{tree:37,planting:7,total:90,used:90,fieldStock:Array(103).fill(42)}}}
  home.visible=true
  await nextTick()
  assert.equal(panel.activeFarm.value.plants.length,103)
  assert.equal(panel.activeFarm.value.total,90)
  assert.equal(panel.activeFarm.value.used,90)
  home.visible=false
  home.visible=true
  await nextTick()
  assert.equal(refreshed,1)
  home.visible=false
  home.read=async()=>({bag,field:{tree:37,planting:7,plotsUnknown:true}})
  await panel.run(true)
  assert.equal(panel.activeFarm.value.plants.length,103)
  assert.match(panel.message.value,/已保留上次结果/)
  home=mount('005',5,home.read)
  await panel.run(true)
  assert.equal(panel.activeFarm.value.bag,bag)
  assert.equal(panel.activeFarm.value.total,90)
  assert.ok(actions.includes('enhanced_fruit_plots_missing'))
  home.read=async()=>({field:{tree:37,planting:7}})
  await panel.run(true)
  assert.equal(panel.rules.value.level,7)
  assert.equal(panel.rules.value.tree,37)
  assert.ok(panel.activeFarm.value.marks)
  assert.ok(actions.includes('enhanced_fruit_bag_missing'))
  home.read=async()=>({bag,field:{tree:37,planting:12,plantingComplete:true,plantingPage:true,total:90,used:0,plants:[]}})
  await panel.run(true)
  assert.equal(panel.detected.value.level,12)
  assert.equal(panel.rules.value.level,13)
  assert.ok(actions.includes('enhanced_fruit_level_page'))
  setRule('level',7)
  assert.equal(panel.rules.value.level,7)
  setRule('level','')
  assert.equal(panel.rules.value.level,13)
  home.session=0
  assert.equal(panel.activeFarm.value,undefined)
  const nextPlayer=mount('006',6,async()=>({bag,field:{tree:34,planting:0,total:90,used:0,plants:[]}}))
  await panel.run(true)
  assert.equal(panel.detected.value.level,undefined)
  assert.equal(panel.activeFarm.value,undefined)
  nextPlayer.read=async()=>({bag,field:{tree:34,planting:8,plantingPage:true,total:90,used:0,plants:[]}})
  nextPlayer.visible=true
  await nextTick()
  assert.equal(panel.detected.value.level,8)
  assert.equal(panel.rules.value.level,8)
  assert.equal(panel.activeFarm.value.total,90)
  assert.equal(db.has('xingjian.toolbox.fruit.v1.006.rules'),false)
  mount('003',4,async(_,field)=>{
    assert.equal(field,true)
    return {bag,field:{tree:22,planting:13,total:90,used:1,plants:[{id:23,near:[]}]}}
  })
  await panel.run(true)
  assert.equal(panel.rules.value.level,7)
  assert.equal(panel.activeFarm.value.total,50)
  setRule('tree','')
  setRule('level','')
  assert.equal(panel.activeFarm.value.total,75)
  assert.equal(panel.rules.value.level,13)
  assert.ok(actions.includes('enhanced_fruit_tree_read'))
  assert.ok(actions.includes('enhanced_fruit_level_read'))
  assert.equal(panel.activeFarm.value.used,1)
  assert.equal(panel.activeFarm.value.marks,undefined)
  assert.equal(db.get('xingjian.toolbox.fruit.v1.003.plots'),'18')
  assert.deepEqual(JSON.parse(db.get('xingjian.toolbox.fruit.v1.003.rules')),{})
  mount('003')
  assert.equal(panel.rules.value.level,undefined)
  assert.equal(panel.activeFarm.value,undefined)
})
