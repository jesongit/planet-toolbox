import test from 'node:test'
import assert from 'node:assert/strict'
import {garden} from '../src/runtime-data.ts'
import {manualFarm,plan} from '../src/fruit-plan.ts'
import {plantingMap,inspectTile} from '../src/fruit-layout.ts'
import {dyeColors,growth,matureColors,pityChance,landLimits} from '../src/fruit-rules.ts'

test('手账按已记录的解锁进度跨品种排序，四种策略使用可用格，不推断背包',()=>{
  const a=garden.crops.find(c=>c.name==='番茄').kings[0]
  const b=garden.crops.find(c=>c.name==='辣椒').kings[0]
  const ids=new Set([a.id,b.id])
  for(const bad of [-1,91,1.5,NaN])assert.throws(()=>manualFarm(bad,{marks:{}}))
  for(const total of [0,3,18,35,81,90]) for(const mode of ['fast','collect','crystal','balance']){
    const farm=manualFarm(total,{marks:{[b.key]:1}})
    const p=plan(garden,ids,mode,farm)
    assert.equal(p.blocks.reduce((n,v)=>n+v.size*v.units,0)+p.spare,total)
    assert.equal(farm.bag.size,0)
    if(total&&mode==='collect')assert.equal(p.blocks[0].king.id,a.id)
    if(total)assert.ok(p.blocks.length)
  }
})
const crop=name=>garden.crops.find(c=>c.name===name)
const form=(name,f)=>[...crop(name).forms].find(([,v])=>v===f)[0]
const king=(name,label)=>crop(name).kings.find(k=>k.label===label).id
const supply=(name,n,g=0,a=0)=>[[crop(name).id,n],[form(name,'giant'),g],[form(name,'alien'),a]]
const borders=new Map(['红冰凌花株','蓝月季株','堇紫雏菊株','蓝月季种子','黄百合株','紫罗兰株'].map((name,i)=>
  [600+i,{name,colors:dyeColors(name),seed:name.endsWith('种子')}]))
function run(mode,land,ids,bag,plants=[],rules={}) {
  return plan({...garden,borders},new Set(ids),mode,{total:land,used:plants.length,plants,bag:new Map(bag)},rules)
}
test('A1 不用两格拼异种，单一目标也能借三种辅助，缺奇异无伙伴不补丰硕',()=>{
  const ids=[king('番茄','梦幻')], bag=supply('番茄',40,8)
  const alone=plan({...garden,crops:[crop('番茄')]},new Set(ids),'balance',
    {total:10,used:0,plants:[],bag:new Map(bag)})
  assert.equal(alone.needsPartner,true)
  assert.equal(alone.spare,10)
  const mix=run('balance',18,ids,bag)
  assert.equal(mix.blocks.length,1)
  assert.equal(mix.blocks[0].kind,'quad')
  assert.equal(mix.blocks[0].helper,true)
  assert.ok([mix.blocks[0].b,mix.blocks[0].c,mix.blocks[0].d].every(s=>s.crop.sold && !s.seeds && s.support===4))
  assert.equal(mix.needsShopSeeds,true)
  assert.equal(mix.spare,2)
  assert.equal(run('balance',2,ids,[...bag,...supply('茄子',20)]).blocks.length,0)
  const day=run('balance',6,[king('水稻','梦幻')],supply('水稻',20,0,5))
  assert.equal(day.spare,2)
  assert.equal(day.blocks[0].size,4)
})
test('图 4 逐阶段统计八邻格，中间和边缘、隔日收获的分化权重不同',()=>{
  const [a,b,c,d]=['番茄','辣椒','水稻','茄子'].map(name=>({crop:crop(name)}))
  const m=plantingMap([{kind:'quad',a,b,c,d,size:16,units:1}])
  const x=inspectTile(m,5)
  assert.deepEqual(x.stages.map(s=>s.other),[8,4])
  assert.equal(x.risk,0)
  assert.ok(inspectTile(m,0).alienPercent<x.alienPercent)
  assert.equal(growth([{same:3,other:0},{same:3,other:0}],'茄子').risk,10)
  assert.equal(growth([{same:8,other:0},{same:8,other:0}],'水稻').risk,50)
  assert.equal(growth([{same:3,other:3},{same:3,other:3}],'茄子').risk,0)
})
test('图 6 及花色表，绿青区分、五种双色和无色例外',()=>{
  for(const n of ['青夏雏菊株','青夏朱顶红株'])assert.deepEqual(dyeColors(n),['绿'])
  for(const n of ['雾绒紫罗兰株','白雏菊株','未知花株'])assert.deepEqual(dyeColors(n),[])
  assert.deepEqual(dyeColors('黑绒百合株'),['红'])
  assert.deepEqual(dyeColors('寒霜冰凌花株'),['蓝'])
  for(const [name,colors] of [['堇紫雏菊','蓝紫'],['嫣夜紫罗兰','蓝紫'],['嫣紫小丽花','红紫'],['炽霞帝王花','黄红'],['绮霞大花马齿苋','黄红']])
    assert.deepEqual(dyeColors(name+'株'),[...colors])
  assert.equal(garden.crops.filter(c=>matureColors(c.name).join()!==matureColors(c.name,true).join()).length,13)
})
test('两组草莓仅有四朵蓝花。已用花位、双色、种子不得重复抵扣',()=>{
  const p=run('crystal',6,[king('草莓','蓝霜')],[...supply('草莓',2,2,2),[601,4],[602,5],[603,40]])
  const m=plantingMap(p.blocks)
  assert.equal(m.cells.filter(t=>t?.role==='花').length,4)
  assert.equal(m.cells.filter(t=>t?.role==='备').length,4)
  assert.ok(m.cells.filter(t=>t?.supply).every(t=>t.supply.id===601))
})
test('图 7 轮作可重复五组且共享围花，阈值六和缺花禁止套用',()=>{
  const bag=[...supply('黄瓜',0,12,12),...supply('茄子',0,12,12)]
  const ids=[king('黄瓜','炽阳'),king('茄子','炽阳')]
  const p=run('crystal',80,ids,[...bag,[600,100]])
  assert.equal(p.blocks.length,5)
  assert.ok(p.blocks.every(b=>b.kind==='rotation'&&b.flowers.length===20))
  assert.equal(p.seedlings,40)
  assert.equal(p.spare,0)
  const m=plantingMap(p.blocks)
  m.cells.forEach((t,i)=>{
    if(['苗','次'].includes(t?.role))assert.equal(inspectTile(m,i).pest,12)
  })
  assert.equal(run('crystal',80,ids,[...bag,[600,99]]).blocks.filter(b=>b.kind==='rotation').length,4)
  const y=run('crystal',16,[king('胡萝卜','黄雾'),king('卷心菜','黄雾')],[...supply('胡萝卜',4,2,2),...supply('卷心菜',4,2,2),[604,30]])
  assert.ok(!y.blocks.some(b=>b.kind==='rotation'))
  assert.equal(y.blocks.find(b=>b.king?.threshold===6).flowers.length,5)
})
test('跨作物优先缺少的果王，等级分档与保底只对已知条件生效',()=>{
  const ids=[king('番茄','梦幻'),king('辣椒','梦幻')]
  const bag=[...supply('番茄',6,1,1),...supply('辣椒',6,1,1),[ids[0],1],[605,4]]
  assert.equal(run('collect',3,ids,bag).blocks[0].king.id,ids[1])
  const both=[ids[1],king('番茄','紫霓')]
  assert.equal(run('fast',3,both,bag,[],{level:1}).blocks.length,0)
  assert.ok(run('fast',12,both,bag,[],{level:2}).blocks.every(b=>!b.king))
  assert.equal(run('fast',3,both,bag,[],{level:7}).blocks[0].king.id,ids[1])
  assert.equal(run('fast',3,both,bag,[],{level:13,streak:4}).blocks[0].king.id,both[1])
  assert.equal(run('fast',3,both,bag,[],{streak:4}).chance,undefined)
  assert.deepEqual([0,1,2,3,4].map(pityChance),[10,20,50,60,100])
})
test('在田亲本重排不依赖旧位置，和背包合计一对只排一组，照常用三格',()=>{
  const plants=['giant','alien'].map((f,i)=>({id:form('番茄',f),near:[1-i]}))
  const ids=[king('番茄','梦幻')]
  const a=run('balance',3,ids,[],plants)
  assert.equal(a.spare,0)
  assert.equal(a.focus[0].direct,1)
  assert.equal(a.blocks[0].size,3)
  assert.equal(run('balance',2,ids,[],plants).focus[0].direct,0)
  const full=run('balance',6,ids,[],plants)
  assert.equal(full.focus[0].direct,1)
  plants.forEach(p=>p.near=[])
  assert.deepEqual(run('balance',6,ids,[],plants).blocks,full.blocks)
  assert.deepEqual(run('balance',6,ids,[[plants[0].id,1]],plants.slice(1)).blocks,full.blocks)
})

test('露卡树逐级累计通用耕地奖励，问田等级独立，上限为零时不分地',()=>{
  const limits=landLimits()
  assert.deepEqual(limits,[0,35,40,40,40,45,45,50,50,50,55,55,55,55,55,60,60,65,65,65,
    70,75,75,75,75,80,85,85,...Array(12).fill(90)])
  const reward={galaxy:'通用',gains:[{name:'种植地块',quantity:5}]}
  const levels=[{level:1,unlocks:[]},{level:2,unlocks:[]},{level:3,unlocks:[reward,{...reward,galaxy:'禾夏'}]}]
  assert.deepEqual(landLimits({levels}),[0,35,40])
  assert.deepEqual(landLimits({levels:[null]}),limits)
  const farm={total:0,used:1,plants:[{id:1,near:[]}],bag:new Map()}
  const result=plan(garden,new Set([garden.crops[0].kings[0].id]),'balance',farm,{level:13,tree:1})
  assert.equal(result.blocks.length,0)
  assert.equal(result.spare,0)
})
