import { cookingScan, type decodeCooking } from './proficiency.ts'
import { radiantLetters, radiantTitle, recordTitle, starTitle } from './starTitle.ts'
// All geometry is in 2560 × 1440 game client pixels, excluding window chrome.
export const categories = { creatures: '生物', cooking: '菜肴', furniture: '家具', appearance: '服饰', other: '杂物', plants: '植物' }
type Kind = keyof typeof categories
type Entry = { name: string; key: string; max: number; kind: string; section?: string; aliasOf?: string }

// Plant entries retain their original journal keys. In particular the plant and
// material named 竹子 are two different entries on different codex pages.
function category(item: Entry) {
  return item.kind === 'crops' || item.kind === 'flowers' || item.section === 'plants' ? 'plants' : item.kind
}
type Hit = { name: string; key: string; value: number }
export type Scan = { kind: Kind; proficiency?: boolean; record?: true; radiant?: true; hits: Hit[]; notched?: Pick<Hit, 'name' | 'key'>[]; unrated?: Pick<Hit, 'name' | 'key'>[]; locked?: Pick<Hit, 'name' | 'key'>[] }
type Pattern = { name: string; pixels: Float32Array }
type Box = { x: number; y: number; w: number; h: number }
const W = 2560, H = 1440

function normalize(a: Float32Array) {
  let sum = 0, square = 0
  for (let i = 0; i < a.length; i++) { const v = a[i]; sum += v; square += v * v }
  return center(a, sum, square)
}
function center(a: Float32Array, sum: number, square: number) {
  const mean = sum / a.length, scale = 1 / Math.sqrt(Math.max(1, square - sum * mean))
  for (let i = 0; i < a.length; i++) a[i] = (a[i] - mean) * scale
  return a
}
function dot(a: Float32Array, b: Float32Array) {
  let s = 0
  for (let i = 0; i < a.length; i++) s += a[i] * b[i]
  return s
}
type Glyph = { advance: number; x: number; y: number; w: number; h: number; pixels: Uint8Array }

// Compose on the original baseline before cropping. A separate tight crop per character
// would stretch short glyphs and erase the original spacing between adjacent letters.
function compose(chars: string[], glyphs: Map<string, Glyph>, gridQuotes = false) {
  const stride = (chars.length + 2) * 31, image = new Uint8Array(stride * 62)
  let cursor = 0, left = stride, right = -1, top = 62, bottom = -1
  for (const char of chars) {
    const glyph = glyphs.get(char + (cursor % 4))
    if (!glyph) throw Error(`图鉴模板缺少字符 ${char}`)
    const { x, y, w, h, pixels, advance } = glyph
    const start = Math.floor(cursor / 4) + x
    for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) {
      const v = pixels[j*w+i], p = (j+y)*stride + start+i
      if (v > image[p]) image[p] = v
      if (v <= 100) continue
      left = Math.min(left, start+i); right = Math.max(right, start+i)
      top = Math.min(top, j+y); bottom = Math.max(bottom, j+y)
    }
    // Furniture captions reserve a full CJK cell after the closing quote.
    cursor += gridQuotes && char === '”' ? 124 : advance
  }
  if (right < left) throw Error('图鉴模板为空')
  // Same half-pixel bilinear sampling as the original offline whole-name resize.
  const width = chars.length * 24, out = new Float32Array(width * 24)
  let sum = 0, square = 0
  const columns = new Uint16Array(width), weights = new Float64Array(width)
  for (let i = 0; i < width; i++) {
    const x = Math.max(left, Math.min(right, left + (i+.5)*(right-left+1)/width - .5))
    columns[i] = Math.floor(x)
    weights[i] = x - columns[i]
  }
  for (let j = 0; j < 24; j++) {
    const y = Math.max(top, Math.min(bottom, top + (j+.5)*(bottom-top+1)/24 - .5))
    const dy = y - Math.floor(y), row = Math.floor(y)*stride
    for (let i = 0; i < width; i++) {
      const dx = weights[i], p = row + columns[i]
      const a = image[p]*(1-dx) + image[p+1]*dx
      const b = image[p+stride]*(1-dx) + image[p+stride+1]*dx
      const value = Math.round(a*(1-dy) + b*dy)
      out[j*width+i] = value
      sum += value
      square += value*value
    }
  }
  return center(out, sum, square)
}

export function decodeTemplates(data: ArrayBuffer) {
  const end = 4 + new DataView(data).getUint32(0, true)
  const [names, metrics]: [string[], [string, number[]][]] = JSON.parse(new TextDecoder().decode(new Uint8Array(data, 4, end - 4)))
  const glyphs = new Map<string, Glyph>()
  let offset = end
  for (const [key, [advance, x, y, w, h]] of metrics) {
    glyphs.set(key, { advance, x, y, w, h, pixels: new Uint8Array(data, offset, w*h) })
    offset += w*h
  }
  if (offset + 33 * 51 + 96 * 24 + 24 * 24 !== data.byteLength) throw Error('图鉴模板不完整')
  const words = new Map<number, Pattern[]>()
  const quoted: Pattern[] = []
  for (const name of names) {
    const n = Array.from(name).length
    if (n > 10) continue
    if (!words.has(n)) words.set(n, [])
    if (/^“[^”]+”.+$/.test(name)) quoted.push({ name, pixels: compose(Array.from(name), glyphs, true) })
    // Page titles touch only their own pixels. Name matching still compares every
    // candidate of the observed length, including runners-up in other categories.
    let pixels: Float32Array | undefined
    words.get(n)!.push({ name, get pixels() { return pixels ??= compose(Array.from(name), glyphs) } })
  }
  function readMask(size: number) {
    const values = new Uint8Array(data, offset, size)
    offset += size
    return normalize(Float32Array.from(values))
  }
  return { words, quoted, question: readMask(33*51), unlockTitle: readMask(96*24), unlockStar: readMask(24*24) }
}
type Templates = ReturnType<typeof decodeTemplates>

function frame(buffer: ArrayBuffer) {
  const header = new DataView(buffer), width = header.getUint32(0, true), height = header.getUint32(4, true)
  if (width < 800 || height < 450 || buffer.byteLength !== 8 + width * height * 4) throw Error('请放大游戏窗口后重试')
  const area = { x: 0, y: 0, w: W, h: H }
  const source = { x: 0, y: 0, w: width, h: height }
  const pixels = sampleFrame(new Uint8Array(buffer, 8), width, height, source, area)!
  return { ...pixels, small: width < W/2 || height < H/2 }
}

// Merge horizontal ink runs separated by small character gaps, then adjacent rows.
function boxes(gray: Uint8Array, area: Box, light = false, threshold = 150, gap = 12, stride = W, offset = 0) {
  type Run = { left: number; right: number; box: Box }
  const active: Run[][] = [], regions = new Set<Box>()
  for (let y = area.y; y < area.y + area.h; y++) {
    const row: Run[] = []
    let left = -1, right = -1
    for (let x = area.x; x <= area.x + area.w; x++) {
      const v = gray[y * stride + x - offset]
      if (x < area.x + area.w && (light ? v > threshold : v < threshold)) {
        if (left < 0) left = x
        right = x
      } else if (left >= 0 && (x - right > gap || x === area.x + area.w)) {
        const box = { x: left, y, w: right - left + 1, h: 1 }
        const connected = new Set<Box>()
        for (const runs of active) for (const run of runs) {
          if (run.right + gap + 1 >= left && run.left <= right + gap + 1) connected.add(run.box)
        }
        let end = right
        for (const a of connected) {
          box.x = Math.min(box.x, a.x); end = Math.max(end, a.x + a.w - 1)
          box.y = Math.min(box.y, a.y); regions.delete(a)
        }
        box.w = end - box.x + 1; box.h = y - box.y + 1
        for (const runs of [...active, row]) for (const run of runs) if (connected.has(run.box)) run.box = box
        regions.add(box); row.push({ left, right, box }); left = -1
      }
    }
    active.push(row)
    if (active.length > 5) active.shift()
  }
  return [...regions]
}
function sample(gray: Uint8Array, box: Box, n: number, light = false, stride = W, offset = 0) {
  const width = 24 * n, pixels = new Float32Array(width * 24)
  for (let j = 0; j < 24; j++) for (let i = 0; i < width; i++) {
    const x = box.x + (i + .5) * box.w / width - .5, y = box.y + (j + .5) * box.h / 24 - .5
    const k = Math.floor(y) * stride + Math.floor(x) - offset, u = x % 1, v = y % 1
    const value = (gray[k] * (1-u) + gray[k+1] * u) * (1-v) + (gray[k+stride] * (1-u) + gray[k+stride+1] * u) * v
    pixels[j * width + i] = light ? value : -value
  }
  return normalize(pixels)
}
function page(gray: Uint8Array, templates: Templates) {
  for (const winter of [false, true]) {
    const heads = boxes(gray, { x: 155, y: 22, w: 202, h: 80 }, winter, winter ? 220 : 136)
    for (const box of heads) {
      if (box.h < 26 || box.h > 46 || box.w < 58 || box.w > 180) continue
      const n = winter ? 5 : 2, pixels = sample(gray, box, n, winter)
      // 植物 and 生物 have the same second character. Compare both before deciding.
      let best = 0, runner = 0, selected: Kind | undefined
      for (const kind of Object.keys(categories) as Kind[]) {
        if (winter && kind !== 'creatures') continue
        const pattern = templates.words.get(n)?.find(t => t.name === (winter ? '沐雪季万象' : categories[kind]))
        if (!pattern) continue
        const score = dot(pixels, pattern.pixels)
        if (score > best) { runner = best; best = score; selected = kind }
        else runner = Math.max(runner, score)
      }
      if (selected && best > .62 && best - runner >= .045) return { kind: selected, winter }
    }
  }
  throw Error('请打开图鉴或烹饪列表，或在「图鉴解锁」「破纪录！星级提升」「焕彩个体」提示出现时按 Alt+W')
}

// 普通图鉴以名称中心定位问号。整个搜索区必须在顶栏下方，名称和标记
// 均不能碰到左下收集度或右下排序栏。中间各列仍能读到靠下的完整卡片。
function visibleCard(kind: Kind, item: Entry, box: Box, x: number, y: number) {
  const bottom = box.y + box.h
  if (y - 148 < 160 || bottom > H - 8 || x + 150 >= W) return false
  // 杂物、环境植物和采摘材料页没有左下收集度。
  const hasCollection = kind !== 'other' && item.section !== 'plants'
  const collectionRight = kind === 'creatures' ? 580 : 510
  if (hasCollection && box.x < collectionRight && bottom > 1210) return false
  if (Math.max(box.x + box.w, x + 150) > 1690 && bottom > 1250) return false
  return true
}

// 单横笔画（如「十合一工具架」的「一」）会让同一名称断成两块。
// 只拼接同行、等高且间距很小的字框，仍用完整名称做模板比对。
function gridLabels(gray: Uint8Array, winter: boolean) {
  const labels = boxes(gray, { x: 60, y: 156, w: 2360, h: winter ? 1270 : H - 156 })
    .filter(b => b.h >= 26 && b.h <= 39 && b.w >= 25 && b.w <= 347)
  if (winter) return labels
  const merged: Box[] = []
  for (const b of labels) {
    const a = merged.find(prev => {
      const gap = Math.max(prev.x - b.x - b.w, b.x - prev.x - prev.w)
      return gap >= 0 && gap <= 12 && prev.w + gap + b.w <= 347 &&
        Math.abs(prev.y - b.y) <= 3 && Math.abs(prev.y + prev.h - b.y - b.h) <= 3
    })
    if (!a) { merged.push(b); continue }
    const left = Math.min(a.x, b.x), top = Math.min(a.y, b.y)
    a.w = Math.max(a.x + a.w, b.x + b.w) - left
    a.h = Math.max(a.y + a.h, b.y + b.h) - top
    a.x = left; a.y = top
  }
  return merged
}

// 疑似问号足以阻止新增。清除已有记录还要求形状清晰、位置正确，菜名上方另有一行难度。
function cardState(gray: Uint8Array, x: number, y: number, question: Float32Array, kind: Kind) {
  let uncertain = false
  const expectedTop = y - (kind === 'cooking' ? 112 : 94)
  for (let top = y - 148; top <= y - 78; top += 2) for (let left = x + 86; left <= x + 116; left += 2) {
    let sum = 0, square = 0, cross = 0, k = 0
    for (let j = 0; j < 51; j++) {
      const start = (top + j) * W + left
      for (let i = start; i < start + 33; i++) {
        const v = gray[i] - 240
        sum += v; square += v * v; cross += v * question[k++]
      }
    }
    const norm = Math.sqrt(Math.max(1, square - sum * sum / k))
    if (cross <= .60 * norm) continue
    uncertain = true
    if (cross >= .86 * norm && Math.abs(top - expectedTop) <= 6 && Math.abs(left - x - 101) <= 6) return 'locked'
  }
  return uncertain ? 'uncertain' : 'unlocked'
}

// The bottom turn of the inset survives even when a special badge covers
// its vertical edge. Probe the two sides of the curve, never the badge itself.
const dishInset = [[54,70], [61,71], [67,73], [71,74], [75,75], [79,77], [82,79]]
function hasDishInset(rgba: Uint8Array, width: number, height: number, x: number, y: number) {
  const matches = (u: number, v: number, base: boolean) => {
    const k = (Math.floor(v*height/H)*width + Math.floor(u*width/W))*4
    return Math.abs(rgba[k] - (base ? 235 : 245)) <= 5 &&
      Math.abs(rgba[k+1] - (base ? 233 : 245)) <= 4 &&
      Math.abs(rgba[k+2] - (base ? 213 : 229)) <= 6
  }
  for (let dy = -3; dy <= 3; dy++) {
    let count = 0
    for (const [u, v] of dishInset) {
      const edge = y - v + dy
      if (matches(x+u, edge-4, true) && matches(x+u, edge+4, false)) count++
    }
    if (count >= 6 && matches(x+54, y-73+dy, true) && matches(x+79, y-73+dy, false) &&
      matches(x+76, y-85+dy, true) && matches(x+50, y-81+dy, true)) return true
  }
  return false
}

// Locked cards can have different corner badges. Require affirmative evidence
// from the dish and the base on the ordinary recipe grid only.
function dishState(gray: Uint8Array, rgba: Uint8Array, width: number, height: number,
  x: number, y: number, state: ReturnType<typeof cardState>) {
  if (state === 'uncertain') return state
  // The central icon excludes the rim, difficulty text and question area.
  let colored = 0
  for (let dy = 112; dy <= 204; dy += 4) for (let dx = -60; dx <= 60; dx += 4) {
    if (y - dy < 160) continue
    const k = (Math.floor((y-dy)*height/H)*width + Math.floor((x+dx)*width/W))*4
    const r = rgba[k], g = rgba[k+1], b = rgba[k+2]
    if (Math.max(r,g,b) - Math.min(r,g,b) > 40) colored++
  }
  // Check the transition from the shaded base to the pale page.
  const rim = (sign: number) => {
    let matched = 0
    for (const [dx, dy] of [[74,74], [87,79], [97,85], [107,91], [115,99]]) {
      const i = (y-dy)*W + x + sign*dx
      const inside = gray[i-7*W], outside = gray[i+7*W]
      if (inside >= 135 && outside >= 235 && outside - inside >= 14) matched++
    }
    return matched >= 4
  }
  const shaded = gray[(y-78)*W+x] < 224 && gray[(y-78)*W+x-30] < 224 && gray[(y-78)*W+x+30] < 224
  if (state === 'locked') return colored >= 20 || shaded ? 'uncertain' : state
  // Resampling can bleed badge pixels into the last arc probes. Retest
  // the full pattern slightly inward, only for the non-destructive report.
  if (!shaded && colored < 20 && [0, 3, 6].some(dx => hasDishInset(rgba, width, height, x-dx, y))) return 'notched'
  if (colored < 20 || !shaded || !rim(-1)) return 'uncertain'
  if (rim(1)) return 'unlocked'
  // A special dish keeps its badge after unlocking. Verify the exposed lower
  // arc and its gradient independently of the badge artwork. A blank corner
  // or a missing right side alone must never authorize an import.
  if (colored < 100 || hasDishInset(rgba, width, height, x, y)) return 'uncertain'
  // Sample the center, clear of either corner and the dish itself.
  for (const dx of [-32, -16, 0, 16, 32]) {
    const p = (y-74)*W+x+dx
    if (gray[p] < 135 || gray[p] >= 224 || gray[p-16*W]-gray[p] < 8) return 'uncertain'
  }
  for (const [dx, dy] of [[30, 67], [44, 68], [56, 70], [66, 72], [74, 74]]) {
    const p = (y-dy)*W+x+dx
    const base = gray[p-5*W], page = gray[p+6*W]
    if (base < 135 || page < 235 || page-base < 20 || gray[p-22*W]-base < 8) return 'uncertain'
  }
  return 'unlocked'
}

// Manual grid only. Probe the strokes and counters of M, A and X separately on
// their dark backing. Neither three gold stars nor a solid gold strip qualifies.
const maxLetters = [
  { ink: [[-34,-7],[-20,-7],[-36,0],[-18,0],[-38,6],[-27,5],[-16,6]], gaps: [[-27,-7],[-33,7],[-21,7]] },
  { ink: [[0,-7],[-4,0],[4,0],[0,5],[-7,7],[7,7]], gaps: [[-9,-6],[9,-6],[0,10]] },
  { ink: [[19,-7],[29,-7],[24,0],[19,7],[29,7]], gaps: [[16,0],[32,0],[24,9]] },
]
function maxBadge(gray: Uint8Array, gold: Int16Array, x: number, y: number) {
  let backing = false
  // The selected card lowers its caption by about 5 normalized pixels.
  // Search upward too, still requiring every letter, counter and dark backing.
  for (let dy = -10; dy <= 3; dy++) for (let dx = -4; dx <= 4; dx++) {
    const center = (y-51+dy)*W + x+dx
    if (gray[center-45] > 145 || gray[center+40] > 145 || gray[center-15*W] > 145) continue
    if (gray[center-25*W] > 165 && gray[center+23*W] > 165) backing = true
    if (maxLetters.every(({ ink, gaps }) =>
      ink.every(([u,v]) => gray[center+v*W+u] > 165 && gold[center+v*W+u] > 55) &&
      gaps.every(([u,v]) => gray[center+v*W+u] < 155))) return 4
  }
  // Partial lettering on an identifiable badge must not count as ordinary stars.
  const top = (y-66)*W+x
  if (gray[top-8] < 145 && gray[top] < 145 && gray[top+8] < 145 && gray[top+38*W] > 165) backing = true
  return backing ? 0 : undefined
}

// Test the three possible symmetric star arrangements. White outlines separate stars on gold badges.
function stars(gold: Int16Array, x: number, y: number, winter: boolean) {
  const pitch = winter ? 26.5 : 32.5
  const at = (dx: number, dy: number) => gold[(y - 49 + dy) * W + x + Math.round(dx)]
  const badge = winter && at(-48, 0) > 55 && at(48, 0) > 55
  const present = (dx: number) => {
    let center = 0, left = 0, right = 0
    for (let j = -5; j <= 5; j++) for (let i = -4; i <= 4; i++) center += at(dx+i, j)
    for (let i = -4; i <= 4; i++) {
      right += Math.min(...[9,10,11,12,13,14,15].map(r => at(dx+r,i)))
      left += Math.min(...[9,10,11,12,13,14,15].map(r => at(dx-r,i)))
    }
    return center / 99 > 75 && (!badge || center / 99 - Math.max(left, right) / 9 > 43)
  }
  const mid = present(0), l = present(-pitch), r = present(pitch)
  if (mid) return l === r ? (l ? 3 : 1) : 0
  return present(-pitch/2) && present(pitch/2) ? 2 : 0
}

const recordMask = normalize(recordTitle.slice()), promotionMask = normalize(starTitle.slice())

const radiantMask = normalize(radiantTitle.slice())
const letters = radiantLetters.map((mask, i) => ({ dx: [26, 63, 91][i], w: i ? 28 : 37, mask: normalize(mask.slice()) }))

// The popup badge is larger than the grid MAX. All three gold letters must
// match at one shared position against the dark backing, even on a small crop.
function popupMax(gray: Uint8Array, gold: Int16Array, title: Box, stride: number, offset: number) {
  for (let dy = -2; dy <= 2; dy++) for (let dx = -2; dx <= 2; dx++) {
    const x = title.x + dx, y = title.y + 96 + dy
    if (letters.every(letter => {
      const box = { x: x + letter.dx, y, w: letter.w, h: 30 }
      if (dot(sample(gray, box, 1, true, stride, offset), letter.mask) < .72) return false
      let ink = 0, backing = 0
      for (let j = 0; j < box.h; j++) for (let i = 0; i < box.w; i++) {
        const k = (y+j)*stride + box.x+i-offset
        if (gray[k] > 165 && gold[k] > 55) ink++
        if (gray[k] < 145) backing++
      }
      return ink > 180 && backing > 180
    })) return true
  }
  return false
}

// The exclamation mark leaves a gap before 星级提升. Verify both gold text runs independently.
function unlockScan(gray: Uint8Array, gold: Int16Array, templates: Templates, items: Entry[], stride = W, offset = 0, onTitle?: () => void): Scan | undefined {
  const strip = { x: 1970, y: 140, w: 480, h: 1100 }
  const regions = boxes(gray, strip, false, 194, 12, stride, offset)
  const isHeading = (b: Box) => b.w >= 109 && b.w <= 144 && b.h >= 28 && b.h <= 37
  const headings = regions.filter(isHeading)
  // Wide wings can join the title across the character gap. Re-segment only
  // the affected rows at the text column, retaining the original moving banners.
  const textLeft = 2044
  const joined = regions.filter(b => b.x < textLeft && b.x + b.w >= textLeft + 109 && b.w > 144 && b.h >= 28)
  if (joined.length) {
    const column = { ...strip, x: textLeft, w: strip.x + strip.w - textLeft }
    for (const b of boxes(gray, column, false, 194, 12, stride, offset)) {
      if (isHeading(b) && b.x > textLeft && b.x <= textLeft + 10 &&
        joined.some(r => r.y <= b.y && b.y+b.h <= r.y+r.h && b.x+b.w <= r.x+r.w) &&
        !headings.some(h => h.x === b.x && h.y === b.y)) headings.push(b)
    }
    headings.sort((a, b) => a.y - b.y || a.x - b.x)
  }
  function matchesTitle(box: Box, mask: Float32Array) {
    let yellow = 0
    for (let y = box.y; y < box.y+box.h; y += 2) for (let x = box.x; x < box.x+box.w; x += 2) {
      if (gold[y*stride+x-offset] > 65) yellow++
    }
    return yellow >= 130 && dot(sample(gray, box, 4, true, stride, offset), mask) >= .72
  }
  // A cropped automatic scan must not choose between two overlapping unlock notifications.
  // The manual full-frame path still returns the first complete match.
  let result: Scan | undefined
  let sawTitle = false
  for (const title of headings) {
    if (title.x + title.w > 2315) continue
    const promotion = title.w <= 120
    const radiant = title.w >= 127 && matchesTitle(title, radiantMask)
    if (promotion) {
      if (!matchesTitle(title, recordMask) || !headings.some(b => b.w >= 127 && Math.abs(b.x-title.x-139) <= 3 &&
        Math.abs(b.y-title.y) <= 2 && matchesTitle(b, promotionMask))) continue
    } else if (title.w < 127 || (!radiant && !matchesTitle(title, templates.unlockTitle))) continue
    if (offset && sawTitle) return
    sawTitle = true
    onTitle?.()
    const row = { x: title.x-10, y: title.y+38, w: Math.min(330, W-title.x-12), h: 48 }
    const runs = boxes(gray, row, false, 150, 12, stride, offset)
    const labels = runs.filter(b => Math.abs(b.x-title.x) < 9 && b.h >= 26 && b.h <= 39)
    if (labels.length !== 1) continue
    const label = labels[0], n = Math.round(label.w/34.7)
    // A split or clipped furniture label can itself start with a valid shorter name.
    if (!n || label.x+label.w >= row.x+row.w || runs.some(b => b !== label && b.w > 4 && b.h > 4)) continue
    function rank(box: Box) {
      const pixels = sample(gray, box, n, false, stride, offset)
      let best = 0, second = 0, name = ''
      for (const word of templates.words.get(n) ?? []) {
        const score = dot(pixels, word.pixels)
        if (score > best) { second = best; best = score; name = word.name }
        else second = Math.max(second, score)
      }
      return { name, best, gap: best-second }
    }
    const { name, best, gap } = rank(label)
    if (gap < .06) continue
    if (best < .78) {
      // Downsampling can erase a thin outer row. Restore the nominal text box
      // only for small symmetric losses, requiring the same unambiguous winner.
      const w = Math.round(n*34.7)-3, y = title.y+45
      if (label.h >= 32 || label.h < 30 || Math.abs(w-label.w) > 2 ||
        Math.abs(label.y+label.h/2-y-16) > 1) continue
      const aligned = rank({ x: label.x-Math.round((w-label.w)/2), y, w, h: 32 })
      if (aligned.name !== name || aligned.best < .78 || aligned.gap < .06) continue
    }
    // 同一家具的制作资料与正式图鉴可能同名。只接受手账已核实的别名关系，
    // 不能仅凭同名、相同图标或只有一项可标记就消除歧义。
    const matches = items.filter(i => i.name === name)
    const entry = matches.find(i => i.max > 0)
    if (!entry || matches.some(i => i !== entry && !(entry.kind === 'furniture' &&
      i.kind === 'furniture' && i.max === 0 && i.aliasOf === entry.key && i.key !== entry.key))) continue
    const { key, max } = entry, kind = category(entry)
    if (!max || !Object.hasOwn(categories, kind) || (kind === 'plants' && max !== 1)) continue
    if (promotion && kind !== 'creatures') continue
    let value = 1
    if (radiant) {
      if (kind !== 'creatures' || max !== 4 || !popupMax(gray, gold, title, stride, offset)) continue
      value = 4
    } else if (kind === 'creatures') {
      // Unlock stars are muted, left aligned and below the name, unlike the codex grid.
      const region = { x: title.x-3, y: title.y+88, w: promotion ? 158 : 114, h: 40 }
      const marks = boxes(gray, region, false, 207, 1, stride, offset)
        .filter(b => promotion ? b.w > 2 || b.h > 2 : b.w > 4 && b.h > 4).sort((a,b) => a.x-b.x)
      if (!marks.length || marks.length > 3 || marks.some((b,i) =>
        b.w < 16 || b.w > 26 || b.h < 16 || b.h > 26 || Math.abs(b.y + b.h/2 - title.y - 108) > 6 ||
        (i ? b.x-marks[i-1].x < 24 || b.x-marks[i-1].x > 40 : Math.abs(b.x-title.x-8) > 7) ||
        dot(sample(gray, b, 1, true, stride, offset), templates.unlockStar) < .64)) continue
      if (promotion && marks.length < 2) continue
      value = marks.length
    }
    result = { kind: kind as Kind, hits: [{ key, name, value }] }
    if (promotion) result.record = true
    if (radiant) result.radiant = true
    if (!offset) return result
  }
  return result
}

// Keep the full client's pixel centres even though the native buffer contains only the banner.
// The scan is synchronous and never returns the scratch planes. Reuse them across polling ticks.
const unlockArea = { x: 1940, y: 110, w: 620, h: 1290 }
function planes({ w, h }: Box) {
  return { gray: new Uint8Array(w*h), gold: new Int16Array(w*h), columns: new Int32Array(w), weights: new Float64Array(w) }
}
let scratch: ReturnType<typeof planes> | undefined
function luma(p: Uint8Array, k: number) {
  return (77*p[k] + 150*p[k+1] + 29*p[k+2]) >> 8
}

// A native gold match alone is not evidence of a popup. Only a matched title
// can yield an unresolved result, and it must never count as a writable scan.
export type UnlockResult = Scan | 'unresolved' | undefined
export function inspectUnlock(buffer: ArrayBuffer, templates: Templates, items: Entry[]): UnlockResult {
  let titled = false
  const scan = recognizeUnlock(buffer, templates, items, () => { titled = true })
  return scan ?? (titled ? 'unresolved' : undefined)
}

export function recognizeUnlock(buffer: ArrayBuffer, templates: Templates, items: Entry[], onTitle?: () => void): Scan | undefined {
  if (!(buffer instanceof ArrayBuffer) || buffer.byteLength < 24) return
  const header = new DataView(buffer)
  const width = header.getUint32(0, true), height = header.getUint32(4, true)
  const left = header.getUint32(8, true), top = header.getUint32(12, true)
  const cw = header.getUint32(16, true), ch = header.getUint32(20, true)
  if (width < 800 || height < 450 || width*height > 33_554_432 || left+cw > width || top+ch > height ||
      !cw || !ch || buffer.byteLength !== 24 + cw*ch*4) return
  const source = { x: left, y: top, w: cw, h: ch }
  const pixels = sampleFrame(new Uint8Array(buffer, 24), width, height, source, unlockArea, scratch ??= planes(unlockArea))
  if (!pixels) return
  const { x, y, w } = unlockArea
  return unlockScan(pixels.gray, pixels.gold, templates, items, w, y*w+x, onTitle)
}

// Read bilinear luma and nearest gold directly from RGBA. Only the target planes
// and one row of interpolation coordinates are allocated, even for a 4K source.
function sampleFrame(rgba: Uint8Array, width: number, height: number, source: Box, area: Box, target = planes(area)) {
  const { x, y, w, h } = area
  const { x: left, y: top, w: cw, h: ch } = source
  const scale = Math.min(width/W, height/H)
  const sx = (i: number) => Math.max(0, Math.min(width - 1.001, (i + .5 - W/2) * scale + width/2 - .5))
  const sy = (i: number) => Math.max(0, Math.min(height - 1.001, (i + .5 - H/2) * scale + height/2 - .5))
  // Reject missing taps rather than filling gaps with black or data from the previous invocation.
  const direct = width === W && height === H
  if (direct) {
    if (left > x || top > y || left+cw < x+w || top+ch < y+h) return
  } else if (left > Math.floor(sx(x)) || top > Math.floor(sy(y)) ||
      left+cw < Math.floor(sx(x+w-1))+2 || top+ch < Math.floor(sy(y+h-1))+2) return
  const { gray, gold, columns, weights } = target, pitch = cw*4
  if (direct) {
    for (let j = 0, i = 0; j < h; j++) {
      let k = (y+j-top)*pitch + (x-left)*4
      for (let a = 0; a < w; a++, i++, k += 4) {
        gray[i] = luma(rgba, k)
        gold[i] = Math.min(rgba[k], rgba[k+1]) - rgba[k+2]
      }
    }
  } else {
    for (let a = 0; a < w; a++) {
      const pos = sx(x+a)
      columns[a] = (Math.floor(pos)-left)*4
      weights[a] = pos % 1
    }
    for (let j = 0, i = 0; j < h; j++) {
      const pos = sy(y+j), v = pos % 1, row = (Math.floor(pos)-top)*pitch
      for (let a = 0; a < w; a++, i++) {
        const k = row+columns[a], u = weights[a]
        gray[i] = (luma(rgba, k)*(1-u) + luma(rgba, k+4)*u)*(1-v) +
          (luma(rgba, k+pitch)*(1-u) + luma(rgba, k+pitch+4)*u)*v
        const c = k + (u >= .5 ? 4 : 0) + (v >= .5 ? pitch : 0)
        gold[i] = Math.min(rgba[c], rgba[c+1]) - rgba[c+2]
      }
    }
  }
  return target
}

function matchGridName(gray: Uint8Array, box: Box, templates: Templates) {
  const n = Math.round(box.w / 34.7), pixels = sample(gray, box, n)
  let best = 0, runner = 0, name = ''
  for (const pattern of templates.words.get(n) ?? []) {
    const score = dot(pixels, pattern.pixels)
    if (score > best) { runner = best; best = score; name = pattern.name }
    else runner = Math.max(runner, score)
  }
  // At small scales a one-pixel crop offset can dominate the difference between two short names.
  if (best > .60 && (best < .78 || best - runner < .06)) {
    const shifts = [-1, 0, 1].flatMap(dx => [-1, 0, 1].map(dy => sample(gray, { ...box, x: box.x + dx, y: box.y + dy }, n)))
    best = runner = 0
    for (const pattern of templates.words.get(n) ?? []) {
      const score = Math.max(...shifts.map(p => dot(p, pattern.pixels)))
      if (score > best) { runner = best; best = score; name = pattern.name }
      else runner = Math.max(runner, score)
    }
  }
  return { name, best, runner }
}

// A closing quote leaves a wider gap before the suffix. Only join these
// fragments for a complete quoted furniture match, never for ordinary text.
function quotedFurniture(gray: Uint8Array, labels: Box[], templates: Templates) {
  const found = new Map<Box, { name: string; best: number; runner: number }>()
  for (const a of labels) for (const b of labels) {
    const gap = b.x - a.x - a.w
    if (gap < 13 || gap > 24 || Math.abs(a.y - b.y) > 3 || Math.abs(a.h - b.h) > 3) continue
    const top = Math.min(a.y, b.y), w = b.x + b.w - a.x
    const box = { x: a.x, y: top, w, h: Math.max(a.y + a.h, b.y + b.h) - top }
    // Verify ink at the top and whitespace below both punctuation marks.
    const quote = (left: number) => {
      let ink = 0, below = 0
      for (let j = 0; j < 28; j++) for (let i = 0; i < 12; i++) {
        if (gray[(a.y + j)*W + left + i] < 150) {
          if (j < 14) ink++
          else below++
        }
      }
      return ink >= 15 && below <= 3
    }
    if (!quote(a.x) || !quote(a.x + a.w - 12)) continue
    let best = 0, runner = 0, name = ''
    for (const pattern of templates.quoted) {
      const n = Array.from(pattern.name).length
      const suffix = Array.from(pattern.name.split('”')[1]).length
      if (Math.abs(w - (n - .5)*34.7) > 6 || Math.abs(b.w - suffix*34.7) > 6) continue
      let score = 0
      for (const l of [-1, 0, 1]) for (const r of [-1, 0, 1]) {
        score = Math.max(score, dot(sample(gray, { ...box, x: a.x+l, w: w+r-l }, n), pattern.pixels))
      }
      if (score > best) { runner = best; best = score; name = pattern.name }
      else runner = Math.max(runner, score)
    }
    if (best >= .82 && best - runner >= .055) found.set(box, { name, best, runner })
  }
  return found
}

type GridAnchor = { x: number; y: number; key: string }
// Both coastal creatures and regular dishes have names shared with special entries.
// Only a matching run of the default grid can identify the ordinary key. Never
// infer an unseen card, clear a duplicate, or use a resolved duplicate as proof.
function gridConfirms(card: GridAnchor, anchors: GridAnchor[], order: Entry[]) {
  const index = order.findIndex(e => e.key === card.key)
  if (index < 0) return false
  const seen = new Set<number>()
  for (const anchor of anchors) {
    if (Math.abs(anchor.y - card.y) > 8) continue
    const offset = Math.round((anchor.x - card.x) / 368.7)
    if (!offset || Math.abs(anchor.x - card.x - offset * 368.7) > 12 ||
      order[index + offset]?.key !== anchor.key) return false
    if (Math.abs(offset) <= 2) seen.add(offset)
  }
  return seen.size >= 2
}

export function recognize(buffer: ArrayBuffer, templates: Templates, items: Entry[], recipes?: ReturnType<typeof decodeCooking>): Scan {
  const { gray, gold, small } = frame(buffer)
  const unlock = unlockScan(gray, gold, templates, items)
  if (unlock) return unlock
  const cooking = recipes && cookingScan(gray, gold, recipes, items, small)
  if (cooking) return cooking
  const { kind, winter } = page(gray, templates)
  const entries = new Map<string, Entry | null>()
  for (const item of items) if (category(item) === kind && item.max) entries.set(item.name, entries.has(item.name) ? null : item)
  const hits = new Map<string, Hit>()
  const locked = new Map<string, Pick<Hit, 'name' | 'key'>>()
  const notched: NonNullable<Scan['notched']> = []
  const unrated = new Map<string, Pick<Hit, 'key' | 'name'>>()
  const anchors: GridAnchor[] = [], pending: (GridAnchor & Hit)[] = []
  const header = new DataView(buffer), width = header.getUint32(0, true), height = header.getUint32(4, true)
  const rgba = new Uint8Array(buffer, 8)
  let order: Entry[] | undefined
  const labels = gridLabels(gray, winter)
  const quoted = kind === 'furniture' && !winter ? quotedFurniture(gray, labels, templates) : undefined
  if (quoted) labels.push(...quoted.keys())
  for (const box of labels) {
    const { w, h } = box, x = box.x + (w >> 1), y = box.y + (h >> 1)
    if (h > 39 || y < 265) continue
    // Crops and flowers have group headings and a wider left margin than trees and materials.
    const aligned = (first: number) => Math.abs(x - first - 368.7 * Math.round((x - first) / 368.7)) <= 14
    if (!winter && (kind === 'plants' ? !aligned(334) && !aligned(306) :
      !aligned(kind === 'creatures' || kind === 'cooking' ? 334 : 306))) continue
    const { best: score, runner: next, name } = quoted?.get(box) ?? matchGridName(gray, box, templates)
    let best = score, runner = next
    let item = entries.get(name)
    // Animal labels have an independent star check. Keep stricter thresholds for other categories.
    const minScore = kind === 'creatures' && width <= 1440 ? .70 : .76
    if (best < minScore || best - runner < .045) continue
    const duplicate = item === null
    if (duplicate && (kind === 'creatures' || kind === 'cooking') && !winter) {
      // Downsampling can trim one side of a label. Recheck both edges against
      // the full dictionary without changing the winning name or its cutoffs.
      if (best < .82 && width <= 1440) {
        const n = Math.round(w / 34.7)
        const edges = [-1, 0, 1].flatMap(l => [-1, 0, 1].map(r =>
          sample(gray, { ...box, x: box.x + l, w: box.w + r - l }, n)))
        for (const pattern of templates.words.get(n) ?? []) {
          const score = Math.max(...edges.map(p => dot(p, pattern.pixels)))
          if (pattern.name === name) best = Math.max(best, score)
          else runner = Math.max(runner, score)
        }
      }
      if (best < .82 || best - runner < .055) continue
      const matches = items.filter(e => e.kind === kind && e.max && e.name === name)
      const special = kind === 'creatures' ? /^creatures:48\d{3}$/ : /^cooking:214\d{4}$/
      const regular = kind === 'creatures' ? /^creatures:43\d{3}$/ : /^cooking:211\d{4}$/
      if (matches.length !== 2 || !matches.some(e => special.test(e.key))) continue
      order ??= items.filter(e => e.kind === kind && regular.test(e.key))
      item = order.find(e => e.name === name)
    }
    if (!item) continue
    if (kind === 'plants' && !aligned(item.section === 'plants' ? 306 : 334)) continue
    if (!winter && !visibleCard(kind, item, box, x, y)) continue
    const certain = !duplicate && best >= .82 && best - runner >= .055
    let value = 1
    if (kind === 'creatures') {
      const max = maxBadge(gray, gold, x, y)
      if (max === 0) continue // Partial MAX cannot be read as stars or absence.
      value = max ?? stars(gold, x, y, winter)
      const question = !winter && cardState(gray, x, y, templates.question, kind) === 'locked'
      if (!value) {
        // Broken stars and occlusions are not a clear, empty rating strip.
        if (!certain) continue
        let clear = true
        for (let dy = -58; dy <= -40 && clear; dy++) for (let dx = -43; dx <= 43; dx++) {
          const p = (y+dy)*W+x+dx
          if (gold[p] > 55 || gray[p] < 150) { clear = false; break }
        }
        if (clear) (question ? locked : unrated).set(item.key, { key: item.key, name })
        continue
      }
      if (question) continue // Conflicting positive signals.
    } else if (!winter) {
      const mark = cardState(gray, x, y, templates.question, kind)
      const state = kind === 'cooking' ? dishState(gray, rgba, width, height, x, y, mark) : mark
      if (state !== 'unlocked') {
        if (state === 'notched' && certain) notched.push({ key: item.key, name })
        if (state === 'locked' && certain) {
          locked.set(item.key, { key: item.key, name })
          if (kind === 'cooking') anchors.push({ x, y, key: item.key })
        }
        continue
      }
    }
    if (!value || value > item.max) continue
    if (duplicate) {
      pending.push({ x, y, key: item.key, name, value })
      continue
    }
    if ((kind === 'creatures' || kind === 'cooking') && !winter) anchors.push({ x, y, key: item.key })
    if (value > (hits.get(item.key)?.value ?? 0)) hits.set(item.key, { name, key: item.key, value })
  }
  for (const card of pending) {
    const { key, name, value } = card
    if (order && pending.filter(c => c.key === key).length === 1 && gridConfirms(card, anchors, order)) {
      hits.set(key, { key, name, value })
    }
  }
  const scan: Scan = { kind, hits: [...hits.values()] }
  if (unrated.size) scan.unrated = [...unrated.values()]
  if (notched.length) scan.notched = notched
  if (locked.size) scan.locked = [...locked.values()]
  return scan
}

// Only the newly saved group is emphasized. Proficiency levels share the same separator.
export function captureParts(line: string) {
  const parts = /^(已录入.*?　)(新增 .*?)(　·　升星 .*)?$/.exec(line)
  return parts ? [parts[1], parts[2], parts[3] ?? ''] : [line, '', '']
}

const proficiencyLabels = ['', '入门', '掌握', '熟练', '完美']
function scanNames(hits: Hit[], kind: Kind, proficiency: boolean, current: Record<string, number>) {
  const quality = (value: number) => kind === 'creatures' && value === 4 ? '焕彩' : `${value}星`
  const kept = ({ key, value }: Hit) => current[key] > value ? `（保留${quality(current[key])}）` : ''
  if (proficiency) {
    return [4, 3, 2, 1].flatMap(level => {
      const names = hits.filter(hit => hit.value === level).map(hit => hit.name + kept(hit))
      return names.length ? [`${proficiencyLabels[level]} ${level}星　${names.join('、')}`] : []
    }).join('　·　')
  }
  return hits.map(hit => kind === 'creatures'
    ? `${hit.name} ${quality(hit.value)}${kept(hit)}` : hit.name).join('、')
}

export function mergeScan({ kind, hits, proficiency, locked = [], notched = [], unrated = [] }: Scan, current: Record<string, number>) {
  const marks = { ...current }
  const added: Hit[] = [], upgraded: Hit[] = [], existing: Hit[] = []
  const removed = new Map<string, string>()
  const confirmed = proficiency ? [] : locked.filter(entry => !hits.some(hit => hit.key === entry.key))
  // An inset or missing rating alone never authorizes deleting existing journal data.
  const special = [...notched, ...unrated].filter(e => !hits.some(h => h.key === e.key) && !confirmed.some(c => c.key === e.key))
  for (const { key, name } of confirmed) {
    if (!marks[key]) continue
    delete marks[key]
    removed.set(key, name)
  }
  for (const hit of hits) {
    const previous = marks[hit.key] ?? 0
    if (hit.value <= previous) { existing.push(hit); continue }
    if (previous) upgraded.push(hit)
    else added.push(hit)
    marks[hit.key] = hit.value
  }
  const unit = proficiency ? '道' : '个'
  const title = proficiency ? '菜肴熟练度' : categories[kind]
  const names = (list: Hit[]) => scanNames(list, kind, !!proficiency, current)
  const recorded = added.length + upgraded.length
  const skipped = existing.length + confirmed.length + special.length
  const first = [
    added.length && `新增 ${names(added)}`,
    upgraded.length && `升星 ${names(upgraded)}`,
  ].filter(Boolean).join('　·　')
  const unmarked = confirmed.filter(entry => !removed.has(entry.key))
  const second = [
    existing.length && `已有 ${names(existing)}`,
    removed.size && `未解锁，已清除 ${removed.size} 个　${[...removed.values()].join('、')}`,
    unmarked.length && `未解锁 ${unmarked.map(e => e.name).join('、')}`,
    special.length && `未解锁，保留原记录　${special.map(e => e.name).join('、')}`,
  ].filter(Boolean).join('　·　')
  let message = `已录入${title} ${recorded} ${unit}`
  if (first) message += `　${first}`
  if (second) message += `\n未录入 ${skipped} ${unit}　${second}`
  if (!recorded && !skipped) message += proficiency
    ? '\n请让菜肴图标和下方熟练度标识完整显示'
    : '\n请确保名称和物品底板完整可见'
  const entries = [...added, ...upgraded].map(({ key, name, value }) => {
    let detail: string = title
    if (kind === 'creatures') detail += value === 4 ? ' · 焕彩' : ` · ${value}星`
    if (proficiency) detail = `菜肴 · ${proficiencyLabels[value]} ${value}星`
    return { key, name, value, detail }
  })
  return { marks, removed: [...removed.keys()], entries, skipped, changed: recorded > 0 || removed.size > 0, message }
}
