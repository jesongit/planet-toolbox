import test from 'node:test'
import assert from 'node:assert/strict'
import { garden,items,market } from '../src/runtime-data.ts'
import { fruitBook,readTargets,syncMissing,toggleTargets } from '../src/fruit-book.ts'
import { borderGuide,farmSnapshot,plan,strategies } from '../src/fruit-plan.ts'
import { enhancedNotices } from '../src/enhanced-notice.ts'

const {crops} = garden
const get = name => crops.find(c => c.name === name)
const form = (c,f) => [...c.forms].find(([,v]) => v === f)[0]
const king = (c,label) => c.kings.find(k => k.label === label)
const ids = (...kings) => new Set(kings.map(k => k.id))
const stock = (c,n,g=0,a=0) => [[c.id,n],[form(c,'giant'),g],[form(c,'alien'),a]]
const farm = (total,bag,plants=[]) => farmSnapshot({total,used:plants.length,plants},new Map(bag))

test('只按商店种子与变体关联。新增作物自动进入默认选择，果实与其他形态无效',()=>{
  const files={'plants/crops.json':[{id:777,name:'试验种子',maturityDays:1}],
    'plants/variants.json':[{id:10,seedId:777,formCode:'king',fruitId:300},{id:11,seedId:777,formCode:'giant'}]}
  const rows=[10,11].map(id=>({key:'crops:'+id,name:'梦幻果王试验',max:1,icon:''}))
  const build = shop => readTargets(fruitBook(files,shop,rows).crops,null)
  assert.deepEqual([...build({300:{}})],[])
  assert.deepEqual([...build({777:{}})],[10])
  assert.deepEqual([...readTargets(crops,null)],crops.filter(c=>Object.hasOwn(market.shop,c.id)).flatMap(c=>c.kings.map(k=>k.id)))
  assert.equal(readTargets(crops,'[]').size,0)
  assert.throws(()=>readTargets(crops,'["1"]'))
})
test('整组切换，手账只同步有标记位的果王，背包可核对变色果王。两路都保留非格连选择',()=>{
  const a=get('小麦'), other=get('大蒜'), one=king(a,'梦幻'), two=king(a,'青云')
  assert.equal(a.sold,true)
  assert.equal(other.sold,false)
  const original=ids(one,two,other.kings[0])
  const grouped=toggleTargets(original,a.kings)
  assert.equal(grouped.size,a.kings.length+1)
  assert.deepEqual(toggleTargets(grouped,a.kings),ids(other.kings[0]))
  const result=syncMissing([a,other],original,{marks:{[one.key]:1}})
  assert.equal(result.checked,1)
  assert.deepEqual(result.next,ids(two,other.kings[0]))
  const updated=syncMissing([a,other],original,{bag:new Map([[two.id,1],[other.kings[0].id,1],[a.id,30]])})
  assert.deepEqual(updated.next,ids(...a.kings.filter(k=>k!==two),other.kings[0]))
  assert.equal(original.size,3)
})
test('梦幻水稻和辣椒采摘后仍算已有，同株同果只算一项，其他颜色和普通果实不串算',()=>{
  const rice=get('水稻'), pepper=get('辣椒')
  const a=king(rice,'梦幻'), b=king(pepper,'梦幻'), pink=king(pepper,'芝粉')
  const group=[rice,pepper], all=readTargets(group,null)
  const bag=new Map([[120030,1],[120085,3]])
  const result=syncMissing(group,all,{bag})
  assert.deepEqual(result.next,toggleTargets(all,[a,b]))
  assert.equal(result.checked,all.size)
  assert.equal(result.missing,all.size-2)
  bag.set(a.id,1)
  bag.set(pink.fruitId,1)
  const mixed=syncMissing(group,all,{bag})
  assert.deepEqual(mixed.next,toggleTargets(all,[a,b,pink]))
  assert.equal(mixed.missing,all.size-3)
  const normal=items.rows.find(r=>r.key==='crops:'+form(rice,'normal'))
  assert.deepEqual(syncMissing(group,all,{bag:new Map([[normal.fruitId,20],[rice.id,10]])}).next,all)
})
test('图鉴优先将已采摘果实和对应植株视作同一进度，果实不能替代亲本',()=>{
  const rice=get('水稻'), pepper=get('辣椒')
  const a=king(rice,'梦幻'), b=king(pepper,'梦幻')
  const bag=[...stock(rice,1,1,1),...stock(pepper,1,1,1)]
  const first=entry=>plan(garden,ids(a,b),'collect',farm(3,[...bag,entry])).blocks[0].king.id
  for(const [owned,missing] of [[a,b],[b,a]]) {
    assert.equal(first([owned.id,1]),missing.id)
    assert.equal(first([owned.fruitId,1]),missing.id)
  }
  const p=plan(garden,ids(a),'collect',farm(3,[[120030,10]]))
  assert.equal(p.focus[0].direct,0)
})
test('全田按上限重排，11 株在田与收入背包等价，四种策略都能排满 90 格',()=>{
  const c=get('卷心菜'),selected=ids(king(c,'梦幻'))
  const plants=Array.from({length:11},(_,i)=>({id:form(c,i<6?'giant':'alien'),near:[]}))
  const field=farm(90,stock(c,0,24,25),plants), allBag=farm(90,stock(c,0,30,30))
  for(const mode of Object.keys(strategies)){
    const a=plan(garden,selected,mode,field), b=plan(garden,selected,mode,allBag)
    assert.equal(a.hasFieldStock,true)
    assert.equal(b.hasFieldStock,false)
    assert.deepEqual(a.blocks,b.blocks)
    assert.equal(a.focus[0].direct,30)
    assert.equal(a.blocks.reduce((n,b)=>n+b.size*b.units,0),90)
    assert.equal(a.spare,0)
    assert.deepEqual([...field.bag],stock(c,0,24,25))
  }
})
test('满田仍按上限排，问田 2～6 级只攒丰硕奇异，余地能放小阵型时继续排',()=>{
  const c=get('卷心菜')
  const plants=Array.from({length:90},(_,i)=>({id:form(c,i%2?'giant':'alien'),near:[]}))
  const full=farm(90,[],plants)
  for(const mode of Object.keys(strategies)){
    for(const selected of [ids(...c.kings),readTargets(crops,null)]){
      for(const level of [2,3,4,5,6]){
        const p=plan(garden,selected,mode,full,{level})
        assert.equal(p.spare,0)
        assert.equal(p.seedlings,90)
        assert.ok(p.blocks.every(b=>!b.king))
        assert.ok(p.blocks.some(b=>b.kind==='same'))
        assert.ok(p.blocks.some(b=>b.kind==='quad'||b.kind==='mix'))
      }
    }
  }
})
test('耕地用量及邻接不完整时拒绝推荐',()=>{
  const plants=Array.from({length:4},()=>({id:42,near:[]}))
  assert.throws(()=>farm(3,[],plants))
  for(const fieldStock of [[0,12],[12],[12,NaN],[12,1.5]]) {
    assert.throws(()=>farmSnapshot({total:90,used:1,fieldStock},new Map()))
  }
  assert.throws(()=>farmSnapshot({total:90,used:1,fieldStock:[1,2],plants},new Map()))
  assert.throws(()=>farm(10,[],[{id:42,near:[1]},{id:42,near:[]}]))
  assert.throws(()=>farmSnapshot({total:8,used:2,plants:[]},new Map()))
})
test('同色异种双日田需要亲本、种子和足够地块，阈值六不用轮作，湖青甜瓜仅青色',()=>{
  const c=get('黄瓜'), e=get('茄子'), yellow=get('胡萝卜'), cabbage=get('卷心菜')
  const red=ids(king(c,'炽阳'),king(e,'炽阳'))
  const bag=[...stock(c,4,2,2),...stock(e,4,2,2)]
  assert.equal(plan(garden,red,'crystal').future.color,'红')
  assert.ok(plan(garden,red,'crystal',farm(16,bag)).blocks.every(b=>b.kind!=='rotation'))
  const supplied={...garden,borders:new Map([[5500,{name:'红向日葵株',colors:['红'],seed:false}]])}
  const p=plan(supplied,red,'crystal',farm(16,[...bag,[5500,20]]))
  assert.equal(p.blocks[0].kind,'rotation')
  assert.equal(p.seedlings,8)
  assert.equal(p.spare,0)
  for(const limit of [0,1,2,15]) assert.ok(!plan(garden,red,'crystal',limit?farm(limit,bag):undefined).blocks.some(b=>b.kind==='rotation'))
  const y=king(yellow,'黄雾')
  const q=plan(garden,ids(y,king(cabbage,'黄雾')),'crystal',farm(16,[...stock(yellow,4,2,2),...stock(cabbage,4,2,2)]))
  assert.ok(!q.blocks.some(b=>b.kind==='rotation'))
  assert.match(borderGuide(garden,y),/5 株黄花/)
  assert.deepEqual(king(get('甜瓜'),'湖青').colors,['青'])
  assert.equal(king(get('番茄'),'芝粉').threshold,4)
})
test('四种策略遵守目标和库存，混种辅助不升级成培养目标，空选择不分地',()=>{
  const c=get('小麦'), d=get('黄瓜')
  const data=farm(26,[...stock(c,12,5,1),...stock(d,20,8,4)])
  for(const mode of Object.keys(strategies)){
    const result=plan({...garden,crops:[c,d]},ids(king(c,'青云')),mode,data)
    assert.equal(result.focus.length,1)
    assert.equal(result.focus[0].direct,1)
    assert.ok(result.blocks.some(b=>b.helper && b.b.crop===d))
    assert.ok(result.blocks.every(b=>b.a.crop===c && (!b.king || b.king.label==='青云')))
    assert.equal(plan(garden,new Set(),mode,data).spare,26)
    for(let size=1;size<105;size+=3){
      const p=plan(garden,readTargets(crops,null),mode,{...data,total:size})
      assert.ok(p.spare>=0)
      assert.equal(p.blocks.reduce((n,b)=>n+b.size*b.units,0)+p.spare,size)
      assert.ok(p.focus.every(s=>(s.crop.sold||s.spent<=s.seeds) && s.direct<=Math.min(s.giant,s.alien)))
    }
  }
})
test('格连种子数量不改变阵型和用量，非格连仍逐粒扣减，亲本按实有数量安排',()=>{
  const cabbage=get('卷心菜'),berry=get('蓝莓')
  assert.ok(cabbage.sold && !berry.sold)
  const selected=ids(king(cabbage,'梦幻'),king(berry,'梦幻'))
  const layout=p=>p.blocks.map(b=>[b.kind,b.size,b.units,b.a.crop.id,b.b?.crop.id,b.c?.crop.id,b.d?.crop.id])
  for(const mode of Object.keys(strategies)){
    const grow=(n,count)=>plan(garden,selected,mode,farm(30,[...stock(cabbage,n,2,2),...stock(berry,count,3,3)]))
    const empty=grow(0,1)
    assert.deepEqual(layout(empty),layout(grow(2,1)))
    assert.deepEqual(layout(empty),layout(grow(100,1)))
    const a=empty.goals.find(s=>s.crop===cabbage)
    assert.equal(a.seeds,0)
    assert.equal(a.direct,2)
    assert.ok(a.spent>=2)
    assert.ok(empty.needsShopSeeds)
    for(const count of [0,1,2,3]){
      const b=grow(0,count).goals.find(s=>s.crop===berry)
      assert.equal(b.spent,count)
      assert.equal(b.direct,count)
    }
    const full=plan(garden,ids(king(cabbage,'梦幻')),mode,farm(3,stock(cabbage,1,1,1)))
    assert.equal(full.needsShopSeeds,false)
    assert.equal(full.seedlings,1)
    // 格连同种双株可以连续多组，混种时非格连搭档也必须有足够种子。
    const same=plan(garden,ids(king(cabbage,'梦幻')),mode,farm(10,stock(cabbage,0,0,8)))
    assert.equal(same.focus[0].same,10)
    const mix=n=>plan({...garden,crops:[cabbage,berry]},ids(king(cabbage,'梦幻')),mode,
      farm(16,[...stock(cabbage,0,8),...stock(berry,n)]))
    assert.equal(mix(0).needsPartner,true)
    assert.equal(mix(4).blocks[0].b.support,4)
    assert.equal(mix(4).seedlings,8)
  }
})
test('推荐浮窗反馈排队与失败，日志不含正文',async()=>{
  const events=[], sent=[]
  const {show}=enhancedNotices(async n=>{sent.push(n);return n.progress?'deferred':'failed'})
  show(e=>events.push(e),'fruit','准备',true)
  show(e=>events.push(e),'fruit','失败')
  await Promise.resolve()
  assert.deepEqual(sent.map(n=>n.feature),['fruit','fruit'])
  assert.deepEqual(events,['enhanced_notice_progress','enhanced_notice_result','enhanced_notice_deferred','enhanced_notice_failed'])
})
