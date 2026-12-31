import type { Crop, King } from './fruit-book.ts'

// world/luca.json 中的通用种植地块奖励。离线开发快照没有露卡树表。
const growthLevels=[3,6,8,11,16,18,21,22,26,27,29]
export function landLimits(raw?:unknown) {
  const fallback=()=>Array.from({length:40},(_,i)=>i===0?0:35+5*growthLevels.filter(n=>n<=i+1).length)
  const levels=(raw as {levels?:unknown})?.levels
  if (!Array.isArray(levels) || !levels.length) return fallback()
  const limits:number[]=[]
  let total=35
  for (const row of levels) {
    if(row?.level!==limits.length+1 || !Array.isArray(row.unlocks))return fallback()
    for (const reward of row.unlocks) {
      if(reward?.galaxy!=='通用')continue
      if(!Array.isArray(reward.gains))return fallback()
      for(const gain of reward.gains) {
        if(gain?.name!=='种植地块')continue
        if(!Number.isSafeInteger(gain.quantity)||gain.quantity<0||total+gain.quantity>90)return fallback()
        total+=gain.quantity
      }
    }
    limits.push(row.level===1?0:total)
  }
  return limits
}

export function validLevel(value:unknown,max:number):number|undefined {
  return typeof value==='number'&&Number.isInteger(value)&&value>=1&&value<=max?value:undefined
}

// 攻略第 3、7 页。成熟株自身色和奇异变色与种子、果王的目标色不同。
const plantColors:Record<string,string> = {
  小麦:'黄红',水稻:'黄红',土豆:'黄红',菠萝:'黄红',胡萝卜:'黄红',玉米:'黄紫',大蒜:'黄紫',
  辣椒:'红黄',火龙果:'红黄',卷心菜:'绿紫',黄瓜:'绿黄',百香果:'紫黄',蓝莓:'蓝红',
  番茄:'红红',草莓:'红红',茄子:'紫紫',甜瓜:'绿黄',
}
export function matureColors(name:string,alien=false) {
  const pair=plantColors[name]
  return !pair ? [] : name==='甜瓜' ? [...pair] : [pair[Number(alien)]]
}

// 只用攻略明确的染色属性，名称中的“青”“紫”并不总是其染色系。
const dyes:Record<string,string> = {
  红:'粉月季 粉紫罗兰 红向日葵 红帝王花 红朱顶红 红美人蕉 红冰凌花 红矮牵牛 杜鹃花丛 黑绒百合 黑绒月季 淡粉向日葵 奶桃小丽花 绯粉风铃草 香槟美人蕉 奶桃大花马齿苋 霞粉大花马齿苋 朝颜矮牵牛',
  黄:'黄百合 黄雏菊 黄小丽花 橙小丽花 黄风铃草 黄向日葵 橘朱顶红 橙美人蕉 黄美人蕉 黄大花马齿苋 橙冰凌花 橙百日菊 银杏树 玉金美人蕉',
  绿:'杉树 苹果树 竹子 山莓丛 灌木丛 绿向日葵 青夏雏菊 青夏朱顶红',
  青:'青风铃草 青百合 青雏菊 青月季 青小丽花 青紫罗兰',
  蓝:'蓝月季 蓝百子莲 浅蓝冰凌花 淡蓝风铃草 摇蓝百子莲 寒霜冰凌花 浅蓝矮牵牛',
  紫:'紫罗兰 紫帝王花 紫百子莲 紫矮牵牛 紫大花马齿苋 黑绒百子莲 星漫风铃草 星什紫罗兰 浅紫矮牵牛',
  蓝紫:'堇紫雏菊 嫣夜紫罗兰',红紫:'嫣紫小丽花',黄红:'炽霞帝王花 绮霞大花马齿苋',
}
const dyeIndex=new Map(Object.entries(dyes).flatMap(([colors,names])=>names.split(' ').map(n=>[n,[...colors]] as const)))
export function dyeColors(name:string) {
  return dyeIndex.get(name.replace(/种子$|株$/,'')) ?? []
}

// 图 8 的主值是焕彩已触发后的条件概率，不等于整株出水晶率。
const crystalRates:Record<string,number> = {
  小麦:19,水稻:18.8,玉米:18.8,蓝莓:18.8,辣椒:25,大蒜:25,番茄:25,甜瓜:25,土豆:25,茄子:25,胡萝卜:25,
  火龙果:23.5,百香果:23.5,菠萝:23.5,卷心菜:23.5,草莓:23.5,黄瓜:23.5,
}
export function crystalRate(c:Crop) { return crystalRates[c.name] ?? 10 }
export function pityChance(streak?:number) { return streak===undefined ? undefined : [10,20,50,60,100][streak] }
export function unlock(k:King) { return k.label==='梦幻'?7:13 }

export type Stage = {same:number; other:number; fed:boolean}
export function growth(stages:Stage[],name:string) {
  let pest=0,giant=1,alien=0
  for (const {same,other,fed} of stages) {
    pest+=3*same-(other>=3?20:0)
    giant+=same*5+(same>=3?10:0)
    alien+=other*5+(fed&&other?10:0)
  }
  const risk=pest<15?0:pest<24?10:pest<35?15:pest<44?30:['小麦','水稻'].includes(name)?50:100
  return {pest:Math.max(pest,0),risk,giant,alien,alienPercent:100*alien/(giant+alien)}
}
