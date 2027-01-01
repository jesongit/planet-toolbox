import { plantingMap, inspectTile } from './fruit-layout.ts'
import { crystalRate, matureColors, pityChance, unlock } from './fruit-rules.ts'
import { kingStock, type Border, type Crop, type Garden, type King } from './fruit-book.ts'

export const strategies = {
  fast:'快速出王', collect:'图鉴优先', crystal:'水晶优先', balance:'均衡储备',
}
export type Strategy = keyof typeof strategies
type Plot = { id:number; near:number[] }
export type Farm = { total:number; used:number; plants:Plot[]; bag:Map<number,number>; marks?:Record<string,number> }

// 没有本岛快照时用等级上限规划。手账仅参与选择目标，不代表背包库存。
export function manualFarm(total:number,source:{bag:Farm['bag']}|{marks:Record<string,number>}):Farm {
  if(!Number.isSafeInteger(total)||total<0||total>90) throw 'incomplete'
  return {total,used:0,plants:[],bag:new Map(),...source}
}

export function farmSnapshot(field:unknown, bag:Farm['bag']):Farm {
  const data = field as Omit<Farm,'bag'> & {fieldStock?:number[]}
  if (!data || !Number.isSafeInteger(data.total) || data.total < 1 || data.total > 10000 ||
      !Number.isSafeInteger(data.used) || data.used<0 || data.used>data.total) throw 'incomplete'
  if (data.fieldStock!==undefined) {
    const {total,used,fieldStock}=data
    if (data.plants!==undefined || !Array.isArray(fieldStock) || fieldStock.length<=used || fieldStock.length>10000 ||
        fieldStock.some(id=>!Number.isSafeInteger(id)||id<=0)) throw 'incomplete'
    return {total,used,plants:fieldStock.map(id=>({id,near:[]})),bag}
  }
  if (!Array.isArray(data.plants) || data.used !== data.plants.length) throw 'incomplete'
  data.plants.forEach((p,i) => {
    if (!p || !Number.isSafeInteger(p.id) || p.id <= 0 || !Array.isArray(p.near) || p.near.length > 8 ||
      new Set(p.near).size !== p.near.length || p.near.some(j => !Number.isInteger(j) || j === i ||
        !Array.isArray(data.plants[j]?.near) || !data.plants[j].near.includes(i))) throw 'incomplete'
  })
  return { ...data, bag }
}

// 全田重新排布。仅把可核实的在田植株按原物品编号并入本次用量计算，
// 不改背包快照，不把幼苗折成种子，也不沿用旧位置的配对或已种次数。
function plantingStock(crops:Crop[],farm?:Farm) {
  const bag=new Map(farm?.bag)
  let hasFieldStock=false
  if(farm?.plants.length && !farm.marks) {
    const forms=new Set(crops.flatMap(c=>[...c.forms.keys()]))
    for(const {id} of farm.plants) {
      if(!forms.has(id))continue
      bag.set(id,(bag.get(id)??0)+1)
      hasFieldStock=true
    }
  }
  return {bag,hasFieldStock}
}

export type Rules = {tree?:number; level?:number; streak?:number}
export type Stock = {
  crop:Crop; targets:King[]; seeds:number; giant:number; alien:number
  spent:number; direct:number; same:number; mixed:number; support:number
}
type Supply = Border & {id:number}
export type Block = {
  kind:'direct'|'rotation'|'same'|'mix'|'quad'; a:Stock; b?:Stock; c?:Stock; d?:Stock
  king?:King; second?:King; units:number; size:number; helper:boolean
  color?:string; flowers?:Supply[]; pending?:boolean; width?:number
}
function countForm(c:Crop, bag:Farm['bag'], form:string) {
  let n=0
  for (const [id,f] of c.forms) if (f===form) n+=bag.get(id)??0
  return n
}

export function borderGuide(garden:Garden, king:King, bag?:Farm['bag']) {
  if (!king.threshold) return '不围花，避开其他染色植物'
  const guide=king.threshold===6?'5 株黄花 + 1 株同种黄色丰硕':king.colors.join('或')+'系活株 ≥ '+king.threshold
  const seeds:string[]=[],dual:string[]=[]
  if (bag) for (const [id,p] of garden.borders) {
    if (!bag.get(id)||p.cropId||!p.colors.some(c=>king.colors.includes(c))) continue
    if (p.colors.length>1) dual.push(p.name)
    else if (p.seed) seeds.push(p.name)
  }
  return [guide,seeds.length?'可先种'+seeds[0]:'',dual.length?dual[0]+'有双色，避免混入':''].filter(Boolean).join(' · ')
}

export const parentColors=(s:Stock)=>[...matureColors(s.crop.name),...matureColors(s.crop.name,true)]
const groupSize=(s:Stock)=>s.crop.days===1?4:2

// 同色共享花位只分配一次。双标花会引入杂色，不自动代替单色活株。
// 独立阵可以调入异种普通成熟株。轮作共用区只放不占耕地的活株。
function supplies(garden:Garden,bag:Farm['bag'],journal:boolean) {
  const unused=new Map(bag)
  const options:Supply[]=[]
  for (const [id,p] of garden.borders) {
    if (!bag.get(id)||p.seed||p.colors.length!==1) continue
    if (p.cropId && garden.crops.find(c=>c.id===p.cropId)?.forms.get(id)!=='normal') continue
    options.push({...p,id})
  }
  const bulk=(p:Supply)=>p.cropId?2:Number(/树|竹子|丛/.test(p.name))
  options.sort((a,b)=>bulk(a)-bulk(b))
  function quote(s:Stock,k:King,room:number,partner?:King) {
    const count=partner?20:Math.min(5,k.threshold)
    const allowed=k.colors.filter(color=>!partner||partner.colors.includes(color))
    if(journal)return {color:allowed[0],flowers:[] as Supply[],land:0,pending:false}
    const choices=allowed.map(color=>{
      const flowers:Supply[]=[]
      let land=0
      for(const p of options) {
        if(!p.colors.includes(color)||p.cropId && (partner||p.cropId===s.crop.id)) continue
        const n=Math.min(count-flowers.length,unused.get(p.id)??0,p.cropId?room-land:count)
        for(let i=0;i<n;i++)flowers.push(p)
        if(p.cropId)land+=Math.max(n,0)
        if(flowers.length===count)break
      }
      return {color,flowers,land}
    }).sort((a,b)=>b.flowers.length-a.flowers.length||a.land-b.land)
    const best=choices[0]
    if (best?.flowers.length===count) return {...best,pending:false}
    // 缺料明确标出空位，不能把种子或别组的花显示为可用围花。
    return {color:best?.color,flowers:best?.flowers??[],land:best?.land??0,pending:count>0}
  }
  function take(flowers:Supply[]) {
    for(const f of flowers)unused.set(f.id,unused.get(f.id)!-1)
  }
  return {quote,take}
}

export function plan(garden:Garden,selected:Set<number>,mode:Strategy,farm?:Farm,rules:Rules={}) {
  const {bag,hasFieldStock}=plantingStock(garden.crops,farm)
  let spare=farm?.total??0
  const blocks:Block[]=[]
  const journal=farm?.marks!==undefined
  const {quote,take}=supplies(garden,bag,journal)
  const level=rules.level
  const chance=level===13?pityChance(rules.streak):undefined
  const high=(chance??0)>=60
  // 无标记位的变色条目为未知，保留勾选，不把它当成已核实的缺项。
  const progress=(k:King)=>journal ? (!k.max?0.5:farm.marks?.[k.key]?0:1) : Number(!kingStock(k,bag))
  const knownGap=(crop:Crop)=>crop.kings.some(k=>selected.has(k.id)&&progress(k)===1)
  const stocks:Stock[]=garden.crops.map(crop=>{
    const targets=crop.kings.filter(k=>selected.has(k.id))
    return {crop,targets,seeds:bag.get(crop.id)??0,giant:countForm(crop,bag,'giant'),alien:countForm(crop,bag,'alien'),
      spent:0,direct:0,same:0,mixed:0,support:0}
  })
  // 手账只列备料需求。背包模式按格连可购范围补种，保留实际库存用于提示。
  const left=(s:Stock)=>journal||s.crop.sold?spare:s.seeds-s.spent
  const pairs=(s:Stock)=>journal?Math.floor(spare/3):Math.min(s.giant,s.alien)-s.direct
  const goals=stocks.filter(s=>s.targets.length)
  const hasHarvest=!journal && goals.some(s=>s.targets.some(k=>kingStock(k,bag)==='fruit'))
  const crystalOnly=mode==='crystal' && goals.some(s=>s.targets.some(k=>k.crystal))
  const focus=goals.filter(s=>!crystalOnly||s.targets.some(k=>k.crystal))
  const eligible=(s:Stock)=>s.targets.filter(k=>(!crystalOnly||k.crystal)&&(level===undefined||level>=unlock(k)))
  const seen=new Map<number,number>()
  const applied=new Map<Crop,number>()
  let future:{a:Stock;b:Stock;color:string}|undefined
  let needsPartner=false
  const readiness=(s:Stock)=>eligible(s).some(k=>k.threshold&&!quote(s,k,0).pending)
  function rank(s:Stock,k:King,pending:boolean) {
    const day=s.crop.days
    const wanted=progress(k)
    const value=k.crystal?crystalRate(s.crop)*(day===1?270:540)/540:0
    const bonus=high && !seen.size && k.crystal && !pending ? 80+value+(day===2?25:0) : 0
    const coverage=seen.get(k.id)??0
    const available=(pending?-40:0)+(journal?wanted*8-Math.min(6,coverage):0)
    if(mode==='collect')return 500*wanted-(journal?300:150)*Math.min(1,coverage)+available+bonus+Number(k.crystal)*2-day
    if(mode==='crystal')return available+bonus+(pending?10:crystalRate(s.crop))+5*wanted+value/2
    if(mode==='fast')return (2-day)*60+available+bonus-(journal?Math.min(5,applied.get(s.crop)??0):0)
    return available+bonus-(applied.get(s.crop)??0)
  }
  const tried=(s:Stock,k:King,n:number)=>{
    seen.set(k.id,(seen.get(k.id)??0)+n)
    applied.set(s.crop,(applied.get(s.crop)??0)+n)
  }
  const targets=focus.flatMap(a=>eligible(a).map(king=>({a,king})))
  const rotations=targets.flatMap(({a,king})=>{
    if(a.crop.days!==2||king.threshold>4||!king.threshold)return []
    return targets.filter(({a:b,king:k})=>a.crop.id<b.crop.id&&b.crop.days===2&&k.threshold<=4&&
      k.colors.some(c=>king.colors.includes(c))).map(({a:b,king:second})=>({a,b,king,second}))
  })
  if(mode==='crystal'&&rotations.length) {
    const {a,b,king,second}=rotations[0]
    future={a,b,color:king.colors.filter(c=>second.colors.includes(c)).join('或')}
  }
  const canRotate=(s:Stock)=>pairs(s)>=2&&left(s)>=4
  // 按现有库存反复比较完整单元。一次只承诺一组，下一组重算花位、种子及亲本余额。
  // 均衡备料留出一部分地给后续亲本，不从手账猜测现有亲本数。
  const reserve=journal&&mode==='balance'&&spare>=12?Math.floor(spare/2):0
  while(spare>reserve) {
    let best=-Infinity,place:(()=>void)|undefined
    for(const {a,king} of targets) {
      const land=3
      if(left(a)<1||land>spare-reserve||pairs(a)<1)continue
      const q=quote(a,king,spare-land)
      const bulky=q.flowers.some(p=>p.cropId||/树|竹子|丛/.test(p.name))
      const score=rank(a,king,q.pending)-(bulky?0.5:0)
      if(score<=best)continue
      best=score
      place=()=>{
        take(q.flowers)
        a.direct++
        a.spent++
        spare-=land+q.land
        tried(a,king,1)
        blocks.push({kind:'direct',a,king,units:1,size:land+q.land,helper:false,...q})
      }
    }
    if(spare-reserve>=16)for(const {a,b,king,second} of rotations) {
      if(!canRotate(a)||!canRotate(b))continue
      const q=quote(a,king,0,second)
      if(q.pending)continue
      const score=Math.min(rank(a,king,false),rank(b,second,false))+12
      if(score<=best)continue
      best=score
      place=()=>{
        take(q.flowers)
        for(const s of [a,b]) { s.direct+=2; s.spent+=4 }
        tried(a,king,4); tried(b,second,4)
        spare-=16
        blocks.push({kind:'rotation',a,b,king,second,units:1,size:16,helper:false,...q})
        future=undefined
      }
    }
    if(!place)break
    place()
  }

  // 只估算备耕方向。按好友每天帮浇、无肥的 12.5% 出紫率分配，
  // 预期产出不进入当日背包。混种区每个位置独立按阶段累计权重。
  const deficit=new Map(focus.map(s=>[s,s.giant-s.alien]))
  const priority=(s:Stock)=>{
    const gap=Math.abs(deficit.get(s)??0)
    const load=s.spent-(journal&&knownGap(s.crop)?5:0)
    const fresh=s.targets.reduce((n,k)=>n+progress(k),0)
    if(mode==='fast')return (2-s.crop.days)*32+gap*2-load
    if(mode==='collect')return fresh*4-6*Number(applied.has(s.crop))+Math.min(3,gap)-load
    if(mode==='crystal')return Number(readiness(s))*15+crystalRate(s.crop)*s.crop.days/3+gap*2-load
    return gap*5-load
  }
  const directions=focus.filter(()=>level===undefined||level>=2)
  function project(block:Block,sign:number) {
    const map=plantingMap([block])
    map.cells.forEach((t,i)=>{
      if(!t?.crop)return
      const s=focus.find(s=>s.crop===t.crop)
      if(!s)return
      const result=inspectTile(map,i)!
      deficit.set(s,deficit.get(s)!+sign*(1-2*result.alienPercent/100)/8)
    })
  }
  const needMix=(s:Stock)=>(deficit.get(s)??0)>0
  const borderShort=blocks.some(b=>b.pending)
  while(spare>=2) {
    const queue=directions.filter(s=>left(s)>0).sort((a,b)=>priority(b)-priority(a))
    let assigned=false
    for(const a of queue) {
      // 余地不足四种混种时，已安排混种且实有亲本均衡的品种可再补完整同种组。
      const canFinish=spare<4 && a.mixed>0 && a.giant===a.alien
      if(!needMix(a)||canFinish) {
        const size=groupSize(a)
        if(left(a)<size||spare<size)continue
        // 若一个品种完全没有奇异来源，无限补充同种丰硕不能形成一对。
        if(!journal&&!a.alien&&!stocks.some(s=>s!==a&&left(s)>0)) {needsPartner=true;continue}
        a.spent+=size; a.same+=size; spare-=size
        deficit.set(a,deficit.get(a)!+size/8)
        const prior=blocks.find(b=>b.kind==='same'&&b.a===a)
        if(prior)prior.units++
        else blocks.push({kind:'same',a,units:1,size,helper:false})
        assigned=true
        break
      }
      // 缺奇异时，可借用未选作物作邻居，但不为它安排果王。
      const candidates=stocks.filter(s=>s!==a&&left(s)>0&&(!journal||focus.includes(s)||s.crop.sold)).sort((x,y)=>
        Number(left(y)>=4)-Number(left(x)>=4)||
        Number(needMix(y))-Number(needMix(x))||
        Number(y.crop.days===a.crop.days)-Number(x.crop.days===a.crop.days)||
        Number(focus.includes(y))-Number(focus.includes(x))||
        priority(y)-priority(x)||left(y)-left(x))
      if(!candidates.length) {needsPartner=true;continue}
      const quad=candidates.length>=3
      const team=[a,...candidates.slice(0,quad?3:1)]
      const n=team.length
      const max=Math.min(...team.map(left),Math.floor(spare/n))
      // 完整周期，A1 不拆成一对，A2 至少两条三株的带。优先保留内圈。
      const count=quad?[4,2,1].find(v=>v<=max):[8,4,3].find(v=>v<=max)
      if(!count)continue
      const size=count*n
      const width=size===4?2:size===6?3:4
      const [first,b,c,d]=team
      const block:Block={kind:quad?'quad':'mix',a:first,b,c,d,units:1,size,width,helper:team.some(s=>!focus.includes(s))}
      // 同种组合可延续原来的 2×2 周期，让相邻区共享边缘。
      const prev=blocks.find(v=>v.kind===block.kind&&v.width===width&&width===4&&v.size+size<=32&&
        [v.a,v.b,v.c,v.d].filter(Boolean).every(s=>team.includes(s!)))
      if(prev) {
        project(prev,-1)
        prev.size+=size
      } else blocks.push(block)
      project(prev??block,1)
      for(const s of team) {
        s.spent+=count
        if(!focus.includes(s))s.support+=count
        else s.mixed+=count
      }
      spare-=size; assigned=true
      break
    }
    if(!assigned)break
  }
  const seedlings=stocks.reduce((n,s)=>n+s.spent,0)
  const needsShopSeeds=!journal&&stocks.some(s=>s.crop.sold&&s.spent>s.seeds)
  const fertilizer=farm&&garden.fertilizer?bag.get(garden.fertilizer)??0:undefined
  const locked=level!==undefined&&targets.length===0&&focus.length>0
  return {hasFieldStock,hasHarvest,goals,focus,targets,blocks,spare,seedlings,needsShopSeeds,fertilizer,future,locked,needsPartner,borderShort,chance}
}
