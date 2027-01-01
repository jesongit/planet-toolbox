import { dyeColors, landLimits, matureColors } from './fruit-rules.ts'

type Row = { key:string; name:string; max:number; icon:string }
type Seed = { id:number; name:string; maturityDays:number; stageIds?:number[] }
type Variant = { id:number; fruitId?:number; seedId:number; formCode:string; mutation?:string }
type Plant = { id:number; name:string }
export type King = Row & { id:number; fruitId?:number; label:string; colors:string[]; crystal:boolean; threshold:number }
export type Crop = {
  id:number; name:string; sold:boolean; days:number; kings:King[]
  forms:Map<number,string>; icons:Map<string,string>
}
export type Border = {name:string; colors:readonly string[]; seed:boolean; cropId?:number}
export type Garden = { land:number[]; crops:Crop[]; fertilizer?:number; borders:Map<number,Border> }

// 资料中的 mutation 描述色系。材质、围花门槛按攻略，独立于商店与图鉴范围。
function king(row:Row, variant:Variant): King {
  const label = row.name.split('果王')[0]
  const crystal = ['炽阳','黄雾','青云','翠雨','蓝霜','紫霓'].includes(label)
  const colors = (variant.mutation || '').split(',').map(s => s.replace(/^变异/, '')).filter(Boolean)
  const threshold = !colors.length ? 0
    : ['黄雾果王胡萝卜','黄雾果王大蒜'].includes(row.name) ? 6
    : crystal || ['芝粉果王番茄','芝粉果王辣椒','瑰黄果王土豆'].includes(row.name) ? 4 : 2
  return { key:row.key, name:row.name, icon:row.icon, max:row.max, id:variant.id, fruitId:variant.fruitId,
    label, crystal, colors, threshold }
}

export function fruitBook(files:Record<string,unknown>, shop:object, rows:Row[]): Garden {
  const list = <T>(key:string): T[] => Array.isArray(files[key]) ? files[key] as T[] : []
  const index = new Map(rows.filter(r => r.key.startsWith('crops:')).map(r => [r.key,r]))
  const variants = list<Variant>('plants/variants.json')
  const crops:Crop[] = []
  for (const seed of list<Seed>('plants/crops.json')) {
    const kings:King[] = [], forms = new Map<number,string>(), icons = new Map<string,string>()
    for (const id of seed.stageIds ?? []) forms.set(id,'sprout')
    for (const variant of variants) {
      if (variant.seedId !== seed.id) continue
      forms.set(variant.id, variant.formCode)
      const row = index.get('crops:' + variant.id)
      if (variant.formCode === 'king' && row) kings.push(king(row,variant))
      else if (row?.icon) icons.set(variant.formCode,row.icon)
    }
    if (kings.length) crops.push({ id:seed.id, name:seed.name.replace(/种子$/, ''), days:seed.maturityDays,
      sold:Object.hasOwn(shop,seed.id), kings, forms, icons })
  }
  const borders:Garden['borders'] = new Map()
  function add(p:Plant, seed:boolean, colors=dyeColors(p.name)) {
    if (colors.length) borders.set(p.id,{ name:p.name, colors, seed })
  }
  for (const flower of list<Plant>('plants/flowers.json')) add(flower,false)
  for (const chain of list<Plant & {stages:Plant[]}>('plants/chains.json')) {
    const colors=dyeColors(chain.name)
    add(chain,true,colors)
    const woody=/树|竹子|丛/.test(chain.name)
    for (const p of chain.stages) {
      if (p.id!==chain.id && (woody || /花苞$/.test(p.name))) add(p,false,colors)
    }
  }
  // 成熟作物能染色，但占耕地。保留亲本和果王，只有普通成熟株可调作外围。
  for (const crop of crops) for (const [id,f] of crop.forms) {
    if (!['normal','giant','alien','small'].includes(f)) continue
    const name=({normal:'',giant:'丰硕',alien:'奇异',small:'瘦小'} as Record<string,string>)[f]+crop.name+'株'
    borders.set(id,{name,colors:matureColors(crop.name,f==='alien'),seed:false,cropId:crop.id})
  }
  const cultivation = files['plants/cultivation.json'] as {fertilizers?:{name:string;itemId:number}[]} | undefined
  const fertilizer = cultivation?.fertilizers?.find(f => f.name === '精品提质肥')?.itemId
  return { crops, fertilizer, borders, land:landLimits(files['world/luca.json']) }
}

export function readTargets(crops:Crop[], raw:string|null) {
  const available = crops.flatMap(c => c.kings.map(k => k.id))
  if (raw === null) return new Set(crops.filter(c => c.sold).flatMap(c => c.kings.map(k => k.id)))
  const saved = JSON.parse(raw)
  if (!Array.isArray(saved) || saved.some(id => !Number.isSafeInteger(id) || id <= 0)) throw Error()
  return new Set<number>(saved.filter(id => available.includes(id)))
}

export function toggleTargets(selected:Set<number>, kings:King[]) {
  const next = new Set(selected)
  const remove = kings.every(k => selected.has(k.id))
  for (const k of kings) if (remove) next.delete(k.id); else next.add(k.id)
  return next
}

// 采摘前后只核对同一变体的进度。果实不并入植株库存，勾选仍用植株编号。
export function kingStock(k:King, bag:ReadonlyMap<number,number>) {
  if ((bag.get(k.id)??0)>0) return 'plant'
  if (k.fruitId && (bag.get(k.fruitId)??0)>0) return 'fruit'
}

type Source = { bag:ReadonlyMap<number,number> } | { marks:Record<string,number> }
export function syncMissing(crops:Crop[], selected:Set<number>, source:Source) {
  const next = new Set(selected)
  let checked = 0, missing = 0
  let hasHarvest = false
  for (const crop of crops) {
    if (!crop.sold) continue
    for (const k of crop.kings) {
      if ('marks' in source && !k.max) continue
      checked++
      const owned = 'bag' in source ? kingStock(k,source.bag) : source.marks[k.key]
      if (owned === 'fruit') hasHarvest = true
      if (owned) next.delete(k.id)
      else { next.add(k.id); missing++ }
    }
  }
  return { next, checked, missing, hasHarvest }
}
