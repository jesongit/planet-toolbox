import assert from 'node:assert/strict'
import test from 'node:test'
import { garden } from '../src/runtime-data.ts'
import { plantingMap, fertilizedCells } from '../src/fruit-layout.ts'
import { plan,strategies } from '../src/fruit-plan.ts'
import { readTargets } from '../src/fruit-book.ts'

const crop = name=>garden.crops.find(c=>c.name===name)
const one = (name,label) => {
  const a={crop:crop(name)}
  return {kind:'direct',a,king:a.crop.kings.find(k=>k.label===label),units:1,size:3}
}
const count = (map,r) => map.cells.filter(c=>c?.role===r).length
function check(map,n) {
  const {width,height,cells}=map
  assert.equal(cells.length,width*height)
  assert.equal(cells.filter(t=>t?.crop).length,n)
  for(const [i,t] of cells.entries()) {
    if(!t)continue
    if(t.crop)assert.ok(t.crop.icons.get('normal'))
    const x=i%width, y=Math.floor(i/width)
    for(let dx=-1;dx<=1;dx++)for(let dy=-1;dy<=1;dy++){
      if(x+dx<0||x+dx>=width)continue
      const near=cells[(y+dy)*width+x+dx]
      if(near)assert.equal(near.unit,t.unit,'不同组须留一格间距')
    }
  }
}
test('独立组保留真实第四格，围花按目标而变，空地和花不扣耕地',()=>{
  for (const [name,label,n] of [['小麦','梦幻',0],['甜瓜','湖青',2],['番茄','芝粉',4],['胡萝卜','黄雾',5]]){
    const m=plantingMap([one(name,label)])
    check(m,3)
    assert.equal(count(m,'花'),n)
    for(const r of ['苗','奇','丰','砖'])assert.equal(count(m,r),1)
    const i=m.cells.findIndex(c=>c?.role==='苗')
    assert.equal(m.cells[i+1].role,'丰')
    assert.equal(m.cells[i-m.width].role,'砖')
    assert.equal(m.cells[i-m.width+1].role,'奇')
  }
})
test('轮作图按品种和日期落格，7×7 内共 16 格耕地，20 株花、8 格砖',()=>{
  const a=one('黄瓜','炽阳'), b=one('茄子','炽阳')
  const m=plantingMap([{...a,kind:'rotation',b:b.a,second:b.king,size:16}])
  check(m,16)
  assert.deepEqual([m.width,m.height,count(m,'花'),count(m,'砖')],[7,7,20,8])
  for(const r of ['苗','次','奇','丰']){
    for (const c of [a,b])assert.equal(m.cells.filter(t=>t?.role===r&&t.crop===c.a.crop).length,2)
  }
  for(const [i,t] of m.cells.entries()){
    if(!['苗','次'].includes(t?.role))continue
    const around=[-8,-7,-6,-1,1,6,7,8].map(d=>m.cells[i+d]).filter(v=>v?.crop===t.crop)
    assert.deepEqual(around.map(v=>v.role).sort(),['丰','奇'])
  }
})
test('四套策略的全图与可用地、种子、亲本逐一核对，同种和混种间隔离，提质肥先给果王苗',()=>{
  const selected=readTargets(garden.crops,null)
  const bag=new Map()
  for(const c of garden.crops){
    bag.set(c.id,16)
    for(const [id,f] of c.forms)if(['giant','alien'].includes(f))bag.set(id,1)
  }
  for(const mode of Object.keys(strategies)){
    for(const total of [12,47,83,104]) {
      const plants=Array.from({length:7},()=>({id:0,near:[]}))
      const result=plan(garden,selected,mode,{total,used:plants.length,plants,bag})
      const m=plantingMap(result.blocks)
      check(m,total-result.spare)
      assert.equal(count(m,'苗')+count(m,'次'),result.seedlings)
      const fed=fertilizedCells(m.cells,2)
      assert.equal(fed.size,Math.min(2,count(m,'丰')))
      assert.equal([...fed].filter(i=>m.cells[i].block.king).length, Math.min(2,count(m,'丰')))
      assert.ok([...fed].every(i=>m.cells[i].role==='苗'))
      assert.equal(fertilizedCells(m.cells,1000).size,count(m,'丰'))
      assert.equal(fertilizedCells(m.cells,0).size,0)
    }
  }
})
test('攻略图 4，奇异优先四种周期平铺，只有两种时隔行，两日丰硕双连格',()=>{
  const choices=['番茄','黄瓜','茄子','土豆'].map(crop)
  function grow(group,total,need){
    const bag=new Map(), selected=new Set()
    for(const c of group) {
      selected.add(c.kings[0].id)
      bag.set(c.id,40)
      for(const [id,f] of c.forms)if(f===need)bag.set(id,8)
    }
    return plan({...garden,crops:group},selected,'balance',{total,used:0,plants:[],bag})
  }
  const quad=grow(choices,16,'giant')
  assert.equal(quad.blocks[0].kind,'quad')
  const map=plantingMap(quad.blocks)
  assert.equal(map.width,4)
  assert.equal(map.height,4)
  assert.equal(fertilizedCells(map.cells,1000).size,0)
  for(const i of [5,6,9,10]){
    const center=map.cells[i].crop
    assert.ok([-5,-4,-3,-1,1,3,4,5].every(d=>map.cells[i+d].crop!==center))
  }
  const order=[...new Set(map.cells.map(t=>t.crop))]
  assert.deepEqual(new Set(order),new Set(choices))
  assert.deepEqual(map.cells.map(t=>order.indexOf(t.crop)),[0,1,0,1,2,3,2,3,0,1,0,1,2,3,2,3])
  const stripe=grow(choices.slice(0,2),16,'giant')
  assert.equal(stripe.blocks[0].kind,'mix')
  const rows=plantingMap(stripe.blocks).cells
  assert.deepEqual(rows.map(t=>t.crop.id),Array.from({length:16},(_,i)=>choices[Math.floor(i/4)%2].id))
  const same=grow(choices.slice(0,1),10,'alien')
  assert.deepEqual(same.blocks.map(b=>[b.kind,b.size,b.units]),[['same',2,5]])
  check(plantingMap(same.blocks),10)
})

test('无地时不画空图，图中混种每行一个品种',()=>{
  assert.deepEqual(plantingMap([]),{width:0,height:0,cells:[]})
  const a=one('小麦','梦幻').a,b=one('辣椒','梦幻').a
  const m=plantingMap([{kind:'mix',a,b,size:8,units:1}])
  check(m,8)
  assert.deepEqual(m.cells.map(t=>t.crop.name),['小麦','小麦','小麦','小麦','辣椒','辣椒','辣椒','辣椒'])
})
