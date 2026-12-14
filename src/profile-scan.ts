import masks from './profile-glyphs.json' with { type: 'json' }

type Glyph = { char: string; ratio: number; mask: Float32Array }
function normal(a: Float32Array) {
  const mean = a.reduce((s, v) => s + v, 0) / a.length
  const norm = Math.sqrt(a.reduce((s, v) => s + (v-mean)**2, 0)) || 1
  return a.map(v => (v-mean)/norm)
}
function decode(text: string) {
  const raw = atob(text)
  return normal(Float32Array.from({ length: raw.length*2 }, (_, i) => (raw.charCodeAt(i>>1) >> (i%2 ? 0 : 4)) & 15))
}
function glyphs(rows: (number | string)[][]): Glyph[] {
  return rows.map(([char, ratio, data]) => ({ char: String(char), ratio: Number(ratio), mask: decode(String(data)) }))
}
const digits = glyphs(masks.uid), letters = glyphs(masks.star)
const selected = decode(masks.selected), phone = decode(masks.phone)
function dot(a: Float32Array, b: Float32Array) { return a.reduce((s, v, i) => s + v*b[i], 0) }

type ProfileScan = { error: string } | { uid: string; starCode: string } | { uid: string; width: number; pixels: number[] }
export function scanProfile(buffer: ArrayBuffer): ProfileScan | undefined {
  if (buffer.byteLength < 8) return
  const header = new DataView(buffer), w = header.getUint32(0,true), h = header.getUint32(4,true)
  if (w < 960 || h < 540 || buffer.byteLength !== 8+w*h*4) return
  const data = new Uint8Array(buffer,8)
  function green(x: number, y: number) {
    const u = (x+.5)*w/2244-.5, v = (y+.5)*h/1264-.5, ix = Math.floor(u), iy = Math.floor(v)
    const p = (iy*w+ix)*4+1, q = p+w*4, a = u-ix, b = v-iy
    return (data[p]*(1-a)+data[p+4]*a)*(1-b)+(data[q]*(1-a)+data[q+4]*a)*b
  }
  function patch(x:number,y:number,width:number,height:number,cols:number,rows:number, read=green) {
    return normal(Float32Array.from({length:cols*rows},(_,i) => read(x+((i%cols+.5)*width/cols)-.5,y+((Math.floor(i/cols)+.5)*height/rows)-.5)))
  }
  function digit(x:number,y:number,rx:number,ry:number,cut:number,alphabet:Glyph[],light=false) {
    const read = (a:number,b:number) => light ? green(a,b) : 255-green(a,b)
    let l=x+rx,r=x-rx,t=y+ry,b=y-ry
    for(let j=y-ry;j<=y+ry;j++) for(let i=x-rx;i<=x+rx;i++) if(read(i,j)>cut){
      l=Math.min(l,i);r=Math.max(r,i);t=Math.min(t,j);b=Math.max(b,j)
    }
    const width=r-l+1,height=b-t+1
    if(width<3 || height<ry*1.1) return ''
    const shape = patch(l,t,width,height,14,18,read)
    const scores = new Map<string,number>()
    for (const g of alphabet) {
      const score=dot(shape,g.mask)-.18*Math.abs(Math.log(width/height/g.ratio))
      scores.set(g.char,Math.max(scores.get(g.char) ?? -2,score))
    }
    const [first,second]=[...scores].sort((a,b)=>b[1]-a[1])
    return first[1]>.55 && first[1]-second[1]>.035 ? first[0] : ''
  }
  const isPhone = dot(phone,patch(212,261,98,35,64,16))>.83 && green(485,199)>218 && green(481,1064)<100
  const isCode = dot(selected,patch(1198,279,176,41,64,16))>.8 && [1174,1278,1385].every(x=>{
    const p = 4*(Math.round(273*h/1264)*w+Math.round(x*w/2244))
    return data[p]>225 && data[p+1]>170 && data[p+1]<225 && data[p+2]<145
  }) && green(960,272)<110 && green(1464,452)<100
  if (!isPhone && !isCode) return
  function watermark() {
    return Array.from({length:9},(_,i)=>{
      const x=Math.round(2069+13.25*i)
      const bg=(green(x,1238)+green(x,1260))/2
      return digit(x,1249,6,10,bg+(235-bg)*.31,digits,true)
    }).join('')
  }
  if (isCode) {
    const starCode=[842,906,970,1034,1111,1175,1239,1303].map(x=>digit(x,453,24,21,110,letters)).join('')
    if(starCode.length!==8) return {error:'星空码无法确认，请在设置页核对'}
    const uid=watermark()
    if(uid.length!==9) return {error:'无法核对右下角 UID，未录入星空码'}
    return {starCode,uid}
  }
  const uid=Array.from({length:9},(_,i)=>digit(Math.round(319+14.75*i),277,7,11,53,digits)).join('')
  if(uid.length!==9 || uid!==watermark()) return {error:'两处 UID 无法核对，未录入'}
  let end=210
  for(let x=215;x<790;x++) for(let y=221;y<257;y++) if(green(x,y)<132) end=x
  if(end<220 || end>730) return {error:'昵称无法确认，未录入'}
  const width=end+7-210
  const pixels=Array.from({length:width*45},(_,i)=>Math.round(green(210+i%width,216+Math.floor(i/width))))
  return {uid,width,pixels}
}
