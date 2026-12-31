import { inventoryRows } from './enhanced-inventory.ts'
import { farmSnapshot, manualFarm, type Farm } from './fruit-plan.ts'
import { validLevel } from './fruit-rules.ts'

export type GardenReading = {bag?:Farm['bag']; field:unknown}
type Field = {
  visiting?:boolean; tree?:unknown; planting?:unknown; plotsUnknown?:boolean
  fieldStock?:unknown; plantingComplete?:boolean; plantingPage?:boolean
}
export type GardenSnapshot = {
  session:number; uid:string; field:Field; bag?:Farm['bag']; farm?:Farm
  levels:{tree?:number; level?:number; complete:boolean}
}

export function gardenReading(data:unknown, uid:string):GardenReading {
  if (!uid || !data || typeof data!=='object' || !('player' in data) || data.player!==uid)
    throw 'account_changed'
  if (!('field' in data) || !('items' in data)) throw 'incomplete'
  const bag=data.items===null ? undefined : new Map(inventoryRows(data,uid,new Map()).map(row=>[row.id,row.count]))
  return {bag,field:data.field}
}

export function sameBag(a?:Farm['bag'], b?:Farm['bag']) {
  if (!a || !b) return a===b
  if (a.size!==b.size) return false
  for (const [id,n] of a) if (b.get(id)!==n) return false
  return true
}

// 仅在同一已确认玩家的本次会话内复用。比较通过前不替换正在显示的种植图。
export function gardenSnapshot(previous:GardenSnapshot|undefined, session:number, uid:string,
  reading:GardenReading, maxTree:number):GardenSnapshot {
  if (('session' in reading && reading.session!==session) || ('uid' in reading && reading.uid!==uid))
    throw 'account_changed'
  const {bag}=reading, field=reading.field as Field
  if (!session || !uid || !field || typeof field!=='object' || Array.isArray(field)) throw 'unreadable'
  const old=previous?.session===session && previous.uid===uid ? previous : undefined
  if (old && sameBag(old.bag,bag) && JSON.stringify(old.field)===JSON.stringify(field)) return old
  const levels={
    tree:field.visiting ? undefined : validLevel(field.tree,maxTree),
    level:validLevel(field.planting,13),
    complete:field.planting===12 && field.plantingComplete===true,
  }
  if (!bag && !levels.tree && !levels.level) throw 'incomplete'
  // 同一场景的残缺读取不能清掉已核实的完整图。拜访和回岛必须重新判断。
  if (old && !!old.field.visiting===!!field.visiting && old.bag && !old.field.plotsUnknown &&
      (!bag || field.plotsUnknown || (old.levels.tree && !levels.tree) || (old.levels.level && !levels.level)))
    throw 'incomplete'
  const farm=!bag ? undefined : field.visiting || field.plotsUnknown
    ? manualFarm(0,{bag}) : farmSnapshot(field,bag)
  return {session,uid,field,bag,farm,levels}
}
