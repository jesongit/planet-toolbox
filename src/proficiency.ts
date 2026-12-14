import type { Scan } from './capture'

const width = 2560
const columns = [195, 458, 722]
type Plane = Uint8Array | Int16Array
function patch(image: Plane, stride: number, x: number, y: number, w: number, h: number, step = 1) {
  const data = new Uint8Array(Math.ceil(w / step) * Math.ceil(h / step))
  let k = 0
  for (let j = 0; j < h; j += step) for (let i = 0; i < w; i += step) data[k++] = image[(y+j)*stride+x+i]
  return data
}

// Normalized correlation ignores the dimming overlay on unavailable ingredients.
function pattern(image: Uint8Array, stride: number, x: number, y: number, w: number, h: number, step: number) {
  const pixels = patch(image, stride, x, y, w, h, step)
  const mean = pixels.reduce((s, v) => s + v, 0) / pixels.length
  const values = Float32Array.from(pixels, v => v - mean)
  const energy = values.reduce((s, v) => s + v*v, 0)
  return (gray: Uint8Array, left: number, top: number) => {
    let sum = 0, squares = 0, cross = 0, k = 0
    for (let j = 0; j < h; j += step) {
      const start = (top+j)*width+left
      for (let i = 0; i < w; i += step) {
        const v = gray[start+i]
        sum += v; squares += v*v; cross += values[k++] * v
      }
    }
    return cross / Math.sqrt(Math.max(1, energy * (squares - sum*sum/k)))
  }
}

// Sample the two gradient directions together. Compare shape and internal texture without card colors.
function edges(image: Uint8Array, side: number, x: number, y: number) {
  const a = new Float32Array(32*32*2)
  let energy = 0, k = 0
  for (let j = 4; j < 68; j += 2) for (let i = 4; i < 68; i += 2) {
    const p = (y+j)*side + x+i
    const u = image[p+1] - image[p-1], v = image[p+side] - image[p-side]
    a[k++] = u; a[k++] = v; energy += u*u + v*v
  }
  const scale = 1 / Math.sqrt(Math.max(1, energy))
  for (let i = 0; i < k; i++) a[i] *= scale
  return a
}

export function decodeCooking(data: ArrayBuffer) {
  let offset = 4 + new DataView(data).getUint32(0, true)
  const keys: string[] = JSON.parse(new TextDecoder().decode(new Uint8Array(data, 4, offset-4)))
  function take(size: number) {
    const result = new Uint8Array(data, offset, size)
    offset += size
    return result
  }
  const anchor = pattern(take(76*76), 76, 0, 0, 76, 76, 3)
  const hat = pattern(take(42*44), 42, 0, 0, 42, 44, 3)
  const badge = take(190*56)
  const goldHat = pattern(badge, 190, 2, 1, 52, 53, 2)
  // Below half scale a single source pixel covers more than two template pixels.
  // Approximate the downsampling and bilinear reconstruction on the same lossless badge.
  const smallHat = new Uint8Array(52*53)
  for (let y = 0; y < 53; y++) for (let x = 0; x < 52; x++) {
    let sum = 0
    for (let j = y-1; j <= y+3; j++) for (let i = x; i <= x+4; i++) {
      sum += badge[Math.max(0, j)*190+i]
    }
    smallHat[y*52+x] = Math.round(sum / 25)
  }
  const smallGoldHat = pattern(smallHat, 52, 0, 0, 52, 53, 2)
  const perfect = pattern(badge, 190, 76, 13, 78, 34, 2)
  const icons = keys.map(key => ({ key, vector: edges(take(70*70), 70, 0, 0) }))
  return { anchor, hat, goldHat, smallGoldHat, perfect, icons }
}
type Library = ReturnType<typeof decodeCooking>

function ranks(gray: Uint8Array, gold: Int16Array, x: number, lib: Library, small: boolean) {
  const found: { y: number; value: number }[] = []
  for (let y = 202; y <= 1292; y++) {
    // A gold chef hat alone is insufficient. Require the lettering on the same gold banner.
    if (gold[y*width+x-32] > 70 && gold[y*width+x+72] > 70) {
      let matched = false
      for (let dx = -5; dx <= 5; dx++) {
        const left = x-95+dx, top = y-28
        const label = lib.perfect(gray, left+76, top+13)
        if (label <= .78) continue
        if (lib.goldHat(gray, left+2, top+1) > .73 ||
            (small && label > .82 && lib.smallGoldHat(gray, left+2, top+1) > .73)) {
          matched = true; break
        }
      }
      if (matched) { found.push({ y, value: 4 }); y += 80; continue }
    }
    const score = (dx: number) => lib.hat(gray, x + dx - 21, y - 22)
    const middle = score(0), left = score(-20), right = score(20)
    if (Math.max(middle, left, right) < .75) continue
    const offsets = [-41,-20,0,20,41]
    const scores = offsets.map(dx => {
      let best = 0
      for (let u = -2; u <= 2; u++) for (let v = -2; v <= 3; v++) {
        best = Math.max(best, lib.hat(gray, x+dx+u-21, y+v-22))
      }
      return best
    })
    const mask = scores.map(v => v >= .83 ? '1' : '0').join('')
    const value = mask === '10101' ? 3 : mask === '01010' ? 2 : mask === '00100' ? 1 : 0
    if (value && !scores.some(v => v > .60 && v < .83)) {
      found.push({ y, value }); y += 80
    }
  }
  return found
}

function identify(gray: Uint8Array, x: number, y: number, lib: Library) {
  // Downsample the card around the hat group, leaving room for off-center handles and bowls.
  const side = 86, roi = new Uint8Array(side*side)
  for (let j = 0; j < side; j++) for (let i = 0; i < side; i++) {
    const p = (y-86+j*2)*width + x-86+i*2
    roi[j*side+i] = (gray[p]+gray[p+1]+gray[p+width]+gray[p+width+1]) >> 2
  }
  const scores = new Float32Array(lib.icons.length)
  for (let dy = 2; dy <= 12; dy++) for (let dx = 2; dx <= 14; dx++) {
    const sample = edges(roi, side, dx, dy)
    for (let i = 0; i < lib.icons.length; i++) {
      const { vector } = lib.icons[i]
      let score = 0
      for (let k = 0; k < vector.length; k++) score += vector[k] * sample[k]
      scores[i] = Math.max(scores[i], score)
    }
  }
  const best = Math.max(...scores), index = scores.indexOf(best)
  scores[index] = 0
  // Identical icons (including both porridge recipes) tie and are intentionally skipped.
  if (best >= .72 && best - Math.max(...scores) >= .055) return lib.icons[index].key
}

export function cookingScan(gray: Uint8Array, gold: Int16Array, lib: Library, items: {key:string; name:string; max:number}[], small = false): Scan | undefined {
  // Bottom-left switch between recipes and free cooking, independent of list scroll position.
  if (lib.anchor(gray, 72, 1335) < .75) return
  const hits = new Map<string, Scan['hits'][number]>()
  for (const x of columns) for (const { y, value } of ranks(gray, gold, x, lib, small)) {
    const key = identify(gray, x, y-107, lib)
    if (!key || (hits.get(key)?.value ?? 0) >= value) continue
    const item = items.find(i => i.key === key)
    if (item && item.max >= value) hits.set(key, { key, name: item.name, value })
  }
  return { kind: 'cooking', proficiency: true, hits: [...hits.values()] }
}
