import display from './shop-display.json' with { type: 'json' }
import templates from './shop-listing-templates.json' with { type: 'json' }

export type ShopListingItem = { itemId: number; name: string; price: number; slots?: number }
export type ShopListingScan = { tab: string; items: ShopListingItem[] }

// Coordinates are relative to the 2244 × 1264 reference game client.
const W = 2244, H = 1264, pitch = 24.55
function normalize(values: Float32Array) {
  let sum = 0, squares = 0
  for (let i = 0; i < values.length; i++) { const v = values[i]; sum += v; squares += v*v }
  const mean = sum / values.length, scale = 1 / Math.sqrt(Math.max(1, squares - sum*mean))
  for (let i = 0; i < values.length; i++) values[i] = (values[i] - mean) * scale
  return values
}
function decode(text: string) {
  const raw = atob(text)
  return normalize(Float32Array.from({ length: raw.length*2 }, (_, i) => (raw.charCodeAt(i >> 1) >> (i%2 ? 0 : 4)) & 15))
}
function similarity(a: Float32Array, b: Float32Array) {
  let s = 0
  for (let i = 0; i < a.length; i++) s += a[i]*b[i]
  return s
}
const title = decode(templates.title), digits = templates.digits.map(decode)
const glyphs = new Map(Object.entries(templates.glyphs).map(([char, [advance, text]]) =>
  [char, { advance: Number(advance), pixels: decode(String(text)) }]))
// Equal advance sequences place every sample at the same coordinates, including
// narrow digits and punctuation. Assign each sequence an index once at load time.
const layouts = new Map<string, number>()
const products = templates.items.map(row => {
  const [itemId, name, price, tabs] = row as [number, string, number, number]
  const letters = Array.from(name, c => glyphs.get(c)!)
  const width = letters.reduce((w, g) => w + g.advance*pitch, 0)
  const key = letters.map(g => g.advance).join(',')
  if (!layouts.has(key)) layouts.set(key, layouts.size)
  return { item: { itemId, name, price }, tabs, letters, width, layout: layouts.get(key)! }
})
const productsByTab = templates.tabs.map((_, tab) => products.filter(p => p.tabs & (1 << tab)))
const offsets = [-1, 0, 1]

function frame(rgba: Uint8Array, width: number, height: number, baseWidth = W, baseHeight = H) {
  const sx = width/baseWidth, sy = height/baseHeight
  function channel(x: number, y: number, offset: number) {
    const u = x*sx - .5, v = y*sy - .5, ix = Math.floor(u), iy = Math.floor(v)
    const p = (iy*width + ix)*4 + offset, q = p + width*4, a = u - ix, b = v - iy
    return (rgba[p]*(1-a)+rgba[p+4]*a)*(1-b) + (rgba[q]*(1-a)+rgba[q+4]*a)*b
  }
  const green = (x: number, y: number) => channel(x, y, 1)

  // 展品名称是米白色（原图 #fffad9，绿蓝差 33）。按色差削弱白色高光和
  // 橙黄背景，再合并 3×3 邻域的笔画，避免单个采样点落在描边或压缩噪点上。
  function displayInk(x: number, y: number) {
    let sum = 0
    for (const dx of offsets) for (const dy of offsets) {
      const g = green(x+dx, y+dy), b = channel(x+dx, y+dy, 2)
      sum += Math.max(0, g-185 - 2*Math.abs(g-b-33))
    }
    return sum
  }

  function patch(x: number, y: number, w: number, h: number, cols: number, rows: number, mode: 'title' | 'name' | 'price' | 'bright' | 'displayName') {
    const values = new Float32Array(cols*rows)
    for (let j = 0; j < rows; j++) for (let i = 0; i < cols; i++) {
      const px = x + ((i+.5)/cols-.5)*w, py = y + ((j+.5)/rows-.5)*h
      if (mode === 'displayName') {
        values[j*cols+i] = displayInk(px, py)
        continue
      }
      const v = green(px, py)
      values[j*cols+i] = mode === 'bright' ? Math.max(0, v-165) : mode === 'title' ? Math.max(0, v-215) : mode === 'name' ? 230-v : v
    }
    return normalize(values)
  }
  return { green, patch }
}
type Frame = ReturnType<typeof frame>

const labels = templates.labels.map(decode)
function shopTab({ green, patch }: Frame) {
  if (similarity(title, patch(185, 71, 150, 42, 60, 18, 'title')) < .62) return
  // Find the active underline, then read its label. Tabs can shift when the shop upgrades.
  let start = 0, end = 0, center = 0
  for (let x = 990; x < 2220; x++) {
    if (green(x, 206) > 240 && green(x, 212) > 240) {
      if (!start) start = x
      end = x
    } else if (start && x-end > 8) {
      if (end-start > 185) {
        if (center || end-start > 300) return
        center = (end+start)/2 + 4.5
      }
      start = 0
    }
  }
  if (!center) return
  const scores = labels.map(() => 0)
  for (let dx = -3; dx <= 3; dx++) {
    const text = patch(center+dx, 169.5, 132, 33, 48, 12, 'title')
    labels.forEach((label, i) => { scores[i] = Math.max(scores[i], similarity(text, label)) })
  }
  const best = Math.max(...scores)
  if (best > .64 && scores.filter(v => v > best-.1).length === 1) return scores.indexOf(best)
}

// Use the top of the dark price strip instead of assuming the list is scrolled to a row boundary.
function* cards({ green }: Frame) {
  for (let y = 448; y < H-54; y++) {
    for (let col = 0; col < 4; col++) {
      const x = 1170.25 + 280.5*col
      const before = green(x-91, y-.5), after = green(x-91, y+.5)
      if (before < 150 || after >= 150) continue
      if ([-91, 91].every(dx => green(x+dx, y-4) > 200 && green(x+dx, y+5) < 95 && green(x+dx, y+42) < 95)) {
        yield { x, y }
      }
    }
  }
}

function product({ green, patch }: Frame, x: number, y: number, tab: number) {
  let left = 110, right = -110
  for (let dx = -105; dx <= 105; dx++) for (let dy = -12; dy <= 12; dy += 2) {
    if (green(x+dx, y+dy) < 160) { left = Math.min(left, dx); right = dx; break }
  }
  if (Math.abs(left+right) > 8 || right-left < 12) return
  const candidates = productsByTab[tab].filter(p => Math.abs(p.width-(right-left+3)) <= 9)
  return matchName(patch, candidates, x, y, pitch, false, price => priceMatches({ green, patch }, x, y+46.5, price))
}

function matchName(patch: Frame['patch'], candidates: typeof products, x: number, y: number, size: number,
  leftAligned: boolean, checkPrice: (price: number) => boolean) {
  const samples: Float32Array[][] = []
  const ranked = candidates.map(p => {
    const cache = samples[p.layout] ??= []
    let score = 0, weakest = 0, offset = 0
    for (const dy of offsets) for (const dx of offsets) {
      let start = x + dx - (leftAligned ? 0 : p.width/2), sum = 0, min = 1
      // Reserve a full row even when a weak letter ends this offset early.
      let slot = offset++ * p.letters.length
      for (const letter of p.letters) {
        const width = size*letter.advance
        const pixels = cache[slot++] ??= patch(start+width/2, y+dy, width, size, 12, 12, leftAligned ? 'displayName' : 'name')
        const s = similarity(pixels, letter.pixels)
        min = Math.min(min, s); sum += s
        start += width
        if (min < .36) break
      }
      const value = .6*sum/p.letters.length + .4*min
      if (value > score) { score = value; weakest = min }
    }
    return { score, weakest, item: p.item }
  }).sort((a,b) => b.score-a.score)
  const best = ranked[0]
  if (!best || best.score < .69 || best.weakest < .55) return
  // Only the best name can pass. Distinct visible prices resolve close names like
  // 蓝调墙板 (1,090) and 蓝调地板 (630). Same-price variants must win on text alone.
  if (!checkPrice(best.item.price)) return
  for (const rival of ranked.slice(1)) {
    if (best.score-rival.score >= .06) break
    if (rival.item.price === best.item.price || checkPrice(rival.item.price)) return
  }
  return best.item
}

function priceMatches({ green, patch }: Frame, x: number, y: number, price: number) {
  const text = String(price), comma = text.length > 3 ? 10 : 0
  const cursor = x + 15.3 - (text.length*19.4 + comma)/2
  if (green(cursor-20, y) < 150 || green(cursor-41, y) > 110) return false
  return priceDigits({ green, patch }, text, cursor, y, false)
}

function priceDigits({ green, patch }: Frame, text: string, cursor: number, y: number, onDisplay: boolean) {
  const step = onDisplay ? 23.5 : 19.4
  for (let i = 0; i < text.length; i++) {
    if (text.length > 3 && i === text.length-3) cursor += onDisplay ? 12 : 10
    const pixels = patch(cursor+step/2, y, onDisplay ? 24 : 20, onDisplay ? 32 : 26, 10, 14, 'price')
    const scores = digits.map(d => similarity(pixels, d)), expected = scores.splice(Number(text[i]), 1)[0]
    if (expected < .73 || expected < Math.max(...scores)+.045) return false
    cursor += step
  }
  return green(cursor+(onDisplay ? 8 : 5), y) < 110
}

// 店内展品交互菜单，按钮字形取自 2560 × 1440 无损画面。
const buy = decode(display.buy), tryOn = decode(display.tryOn), furniture = decode(display.furniture)
function buttonMatches(template: Float32Array, pixels: Float32Array) {
  if (similarity(template, pixels) < .8) return false
  // 拆开检查每个字，避免缺失末字的长按钮仍通过整体匹配。
  const cols = pixels.length / 16
  for (let x = 0; x < cols; x += 16) {
    let dot = 0, a = 0, b = 0
    for (let y = 0; y < 16; y++) for (let i = y*cols+x; i < y*cols+x+16; i++) {
      dot += template[i]*pixels[i]
      a += template[i]**2
      b += pixels[i]**2
    }
    if (dot <= .7*Math.sqrt(a*b)) return false
  }
  return true
}
const displayProducts = productsByTab[templates.tabs.indexOf('服饰家居')]
// 展板等浅色背景也可能比文字更亮。只把横向或纵向两侧都有暗边的亮笔画
// 计入标题宽度，同一列至少命中两处，排除孤立亮点。
function displayNameEnd(green: Frame['green']) {
  for (let x = 2129; x >= 1754; x--) {
    let hits = 0
    for (let y = 770; y <= 805; y += 2) {
      const ink = green(x, y)
      if (ink <= 226) continue
      const edge = ink - 30
      const vertical = green(x-4, y) <= edge && green(x+4, y) <= edge
      const horizontal = green(x, y-4) <= edge && green(x, y+4) <= edge
      if ((vertical || horizontal) && ++hits >= 2) return x
    }
  }
  return 0
}

function displayListing({ green, patch }: Frame): ShopListingScan | undefined {
  if (!buttonMatches(buy, patch(1835, 888, 84, 42, 32, 16, 'bright'))) return
  const clothing = buttonMatches(tryOn, patch(1835, 1001, 84, 42, 32, 16, 'bright'))
  const decor = buttonMatches(furniture, patch(1919, 1001, 252, 42, 96, 16, 'bright'))
  if (clothing === decor) return
  // 服饰家居目录中 6xxxx 是服饰，四位编号为家具。标题左对齐，核对尾端以免截取同名前缀。
  const end = displayNameEnd(green)
  const candidates = displayProducts.filter(p =>
    (clothing ? p.item.itemId >= 60000 && p.item.itemId < 70000 : p.item.itemId < 10000) &&
    Math.abs(1754 + p.width*42/pitch - end) <= 10)
  const item = matchName(patch, candidates, 1754, 788, 42, true, price => {
    if (green(1956, 888) < 150 || green(1986, 888) > 120) return false
    return priceDigits({ green, patch }, String(price), 1991, 888.5, true)
  })
  return { tab: '服饰家居', items: item ? [item] : [] }
}

/** Same little-endian width/height + RGBA client frame as capture.recognize. */
export function recognizeShopListing(buffer: ArrayBuffer): ShopListingScan | undefined {
  if (buffer.byteLength < 8) return
  const header = new DataView(buffer), width = header.getUint32(0, true), height = header.getUint32(4, true)
  if (width < 800 || height < 450 || buffer.byteLength !== 8 + width*height*4) return
  const view = frame(new Uint8Array(buffer, 8), width, height), index = shopTab(view)
  if (index === undefined) return displayListing(frame(new Uint8Array(buffer, 8), width, height, 2560, 1440))
  const tab = templates.tabs[index], items = new Map<number, ShopListingItem>()
  if (index !== 0) for (const {x, y} of cards(view)) {
    const item = product(view, x, y-21.5, index)
    if (!item) continue
    const previous = items.get(item.itemId)
    if (previous) previous.slots = (previous.slots ?? 1) + 1
    else items.set(item.itemId, { ...item })
  }
  return { tab, items: [...items.values()] }
}
