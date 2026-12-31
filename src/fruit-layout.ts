import type { Crop } from './fruit-book.ts'
import type { Block } from './fruit-plan.ts'
import { growth } from './fruit-rules.ts'

export type Role = '苗'|'丰'|'奇'|'次'|'花'|'砖'|'备'
export type Tile = {role:Role; crop?:Crop; block:Block; unit:number; supply?:NonNullable<Block["flowers"]>[number]}
type Shape = {width:number; height:number; tiles:(Tile|null)[]}

// 一组独占一个矩形，空位、砖路与围花均不计耕地。甲乙位用实际品种替换。
const rotation = [
  '· 花 砖 奇 砖 花 ·',
  '花 花 苗 丰 次 花 花',
  '砖 次乙 花 花 花 苗乙 砖',
  '奇乙 丰乙 花 · 花 丰乙 奇乙',
  '砖 苗乙 花 花 花 次乙 砖',
  '花 花 次 丰 苗 花 花',
  '· 花 砖 奇 砖 花 ·',
]
function pattern(b:Block) {
  switch (b.kind) {
    case 'rotation': return rotation
    case 'direct': {
      if (!b.king?.threshold) return ['砖 奇','苗 丰']
      let n = Math.min(5,b.king.threshold)
      return ['花 砖 奇','花 苗 丰','花 花 花'].map(s => s.replace(/花/g,() => n-- > 0 ? '花':'·'))
    }
    case 'same': return b.size === 2 ? ['苗 苗'] : ['苗 苗', b.size === 3 ? '苗 ·' : '苗 苗']
    case 'quad':
    case 'mix': {
      const quad=b.kind==='quad'
      const width=b.width??(b.size===4?2:b.size===6?3:4)
      return Array.from({length:b.size/width},(_,y)=>Array.from({length:width},(_,x)=>
        quad ? ['苗','苗乙','苗丙','苗丁'][(y%2)*2+x%2] : y%2?'苗乙':'苗').join(' '))
    }
  }
}

function shape(block:Block,unit:number):Shape {
  const lines = pattern(block).map(row => row.split(' '))
  let flowerIndex=0
  const tiles = lines.flat().map(code => {
    if (code === '·') return null
    let role = code[0] as Role
    const stock = code[1] === '乙' ? block.b : code[1] === '丙' ? block.c : code[1] === '丁' ? block.d : block.a
    const crop = role === '花' || role === '砖' ? undefined : stock!.crop
    const supply=role==='花'?block.flowers?.[flowerIndex++]:undefined
    if(role==='花' && block.pending && !supply)role='备'
    return {role,crop,block,unit,supply}
  })
  return {width:lines[0].length,height:lines.length,tiles}
}

// 逐列记已占高度，每组连同右侧和下方的隔离带一起放下，不拆阵型。
function pack(shapes:Shape[],limit:number) {
  const heights=Array<number>(limit+1).fill(0)
  let width=0,height=0
  const layout=shapes.map(shape=>{
    let x=0,y=Infinity
    for(let col=0;col+shape.width<=limit;col++){
      const row=Math.max(...heights.slice(col,col+shape.width+1))
      if(row<y){x=col;y=row}
    }
    heights.fill(y+shape.height+1,x,x+shape.width+1)
    width=Math.max(width,x+shape.width)
    height=Math.max(height,y+shape.height)
    return {shape,x,y}
  })
  const cells=Array<Tile|null>(width*height).fill(null)
  for(const {shape:s,x,y} of layout)
    s.tiles.forEach((tile,i)=>{cells[(y+Math.floor(i/s.width))*width+x+i%s.width]=tile})
  return {width,height,cells}
}

export function fertilizedCells(cells:(Tile|null)[], stock:number) {
  // 提质肥只给果王田当轮新苗。攒亲本的 A1、A2、A3 留给好友浇水。
  const result = new Set<number>()
  if (!stock) return result
  for (const day of ['苗','次']) {
    for (const [i,t] of cells.entries()) {
      if (!t?.block.king || t.role !== day) continue
      result.add(i)
      if (result.size >= stock) return result
    }
  }
  return result
}

export function plantingMap(blocks:Block[]) {
  if (!blocks.length) return {width:0,height:0,cells:[]}
  let unit = 0
  const shapes = blocks.flatMap(b => Array.from({length:b.units},()=>shape(b,unit++)))
  shapes.sort((a,b) => b.height-a.height || Number(!!b.tiles.find(t=>t)?.block.king)-Number(!!a.tiles.find(t=>t)?.block.king) || b.width-a.width)
  const min = Math.max(...shapes.map(s=>s.width))
  const score = (m:ReturnType<typeof pack>) => Math.max(m.width,m.height) + Math.min(m.width,m.height)*0.3
  let best = pack(shapes,14)
  for (let n = Math.max(min,Math.min(10,Math.ceil(Math.sqrt(unit)))); n<14; n++) {
    const candidate = pack(shapes,n)
    if (score(candidate) < score(best)) best = candidate
  }
  return best
}

// 以最终落格为准，计算自然生长时每个阶段还在场的邻株。次日播种、
// 收获后留茬、一期作物收走都改变邻域。续种按点格说明另行操作。
export function inspectTile(board:ReturnType<typeof plantingMap>,index:number,fed=false) {
  const {cells,width}=board, t=cells[index]
  if(!t?.crop||!['苗','次'].includes(t.role))return
  const crop=t.crop
  const start=Number(t.role==='次')
  const stages=Array.from({length:crop.days},(_,day)=>{
    let same=0,other=0
    for(let dx=-1;dx<=1;dx++)for(let dy=-1;dy<=1;dy++) {
      if((!dx&&!dy)||index%width+dx<0||index%width+dx>=width)continue
      const n=cells[index+dy*width+dx]
      if(n?.supply?.cropId){other++;continue}
      if(!n?.crop)continue
      const age=start+day-Number(n.role==='次')
      if(age<0||(!n.block.king&&age>=n.crop.days))continue
      if(n.crop===crop)same++
      else other++
    }
    return {same,other,fed}
  })
  return {...growth(stages,crop.name),stages}
}
