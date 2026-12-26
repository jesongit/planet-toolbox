import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { cookingScan, decodeCooking } from '../src/proficiency.ts'
import { decodeTemplates, mergeScan, recognize } from '../src/capture.ts'
import { items } from '../src/model.ts'

const data = readFileSync(new URL('../src/proficiency.bin', import.meta.url))
const templates = decodeCooking(data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength))
const start = 4 + data.readUInt32LE(0)
const hat = start + 76*76, badge = hat + 42*44, icons = badge + 190*56
const gray = new Uint8Array(2560*1440), gold = new Int16Array(gray.length)
function draw(offset, x, y, w, h, scale = 1) {
  for (let i = 0; i < w*scale; i++) for (let j = 0; j < h*scale; j++) {
    gray[(j+y)*2560+x+i] = data[offset + Math.floor(j/scale)*w + Math.floor(i/scale)]
  }
}
function dish(name, x, y) {
  const item = items.find(row => row.kind === 'cooking' && row.name === name)
  const index = templates.icons.findIndex(row => row.key === item.key)
  assert.ok(index >= 0)
  draw(icons+index*4900, x-70, y-177, 70, 70, 2)
}

test('模拟烹饪列表仅接受完整标识，跳过同图配方与缺失的熟练度', () => {
  assert.equal(cookingScan(gray, gold, templates, items), undefined)
  draw(start, 72, 1335, 76, 76)
  dish('炒蟹贝', 195, 400)
  dish('谷物粥', 458, 400)
  dish('时鱼汤', 722, 400)
  dish('蒸海鲜', 195, 707)
  for (const dx of [-41,0,41]) draw(hat, 195+dx-21, 378, 42, 44)
  draw(hat, 458-21, 378, 42, 44)
  // Simulate a gold badge with the guide crop. A missing label must not award four stars.
  draw(badge, 100, 679, 190, 56)
  for (let y = 679; y < 735; y++) gold.fill(120, y*2560+100, y*2560+290)
  const scan = cookingScan(gray, gold, templates, items)
  assert.deepEqual(scan.hits.map(x => [x.name, x.value]), [['炒蟹贝', 3], ['蒸海鲜', 4]])
  const result = mergeScan(scan, { [scan.hits[0].key]: 4, [scan.hits[1].key]: 1 })
  assert.deepEqual(result.message.split('\n'), [
    '已录入菜肴熟练度 1 道　升星 完美 4星　蒸海鲜',
    '未录入 1 道　已有 熟练 3星　炒蟹贝（保留4星）',
  ])
  assert.deepEqual(result.entries.map(entry => entry.detail), ['菜肴 · 完美 4星'])
  assert.match(result.message, /完美 4星　蒸海鲜/)
  assert.equal(result.marks[scan.hits[0].key], 4)
  assert.equal(mergeScan(scan, result.marks).changed, false)
  for (let y = 679; y < 735; y++) gray.fill(0, y*2560+170, y*2560+290)
  assert.deepEqual(cookingScan(gray, gold, templates, items).hits.map(x => x.name), ['炒蟹贝'])
})

test('1024×576 时鱼汤四星仍须金帽、完美文字和金色底纹齐全', () => {
  const atlas = decodeTemplates(readFileSync(new URL('../src/capture-templates.bin', import.meta.url)).buffer)
  gray.fill(0)
  draw(start, 72, 1335, 76, 76)
  dish('时鱼汤', 195, 427)
  draw(badge, 100, 399, 190, 56)
  // The in-list hat and the guide artwork have slightly different spacing.
  for (let y = 399; y < 455; y++) gray.copyWithin(y*2560+106, y*2560+110, y*2560+164)
  const frame = new ArrayBuffer(8+1024*576*4)
  new Uint32Array(frame, 0, 2).set([1024, 576])
  const rgba = new Uint8ClampedArray(frame, 8)
  // Average a 3×3 footprint for each pixel of the first column.
  for (let y = 0; y < 576; y++) for (let x = 0; x < 130; x++) {
    let sum = 0
    const p = Math.floor(y*2.5)*2560 + Math.floor(x*2.5)
    for (let j = 0; j < 3; j++) for (let i = 0; i < 3; i++) sum += gray[p+j*2560+i]
    const v = Math.round(sum/9), banner = y >= 160 && y < 182 && x > 40 && x < 115
    rgba.set(banner ? [v+12, v+12, v-93, 255] : [v, v, v, 255], (y*1024+x)*4)
  }
  const scan = (input, library = templates) => recognize(input, atlas, items, library).hits
  assert.deepEqual(scan(frame, { ...templates, smallGoldHat: () => 0 }), [])
  assert.deepEqual(scan(frame), [{ key: 'cooking:2110027', name: '时鱼汤', value: 4 }])
  for (const [left, right] of [[40, 65], [69, 105]]) {
    const masked = frame.slice(0), pixels = new Uint8Array(masked, 8)
    for (let y = 159; y < 183; y++) for (let x = left; x < right; x++) {
      pixels.set([220, 220, 115, 255], (y*1024+x)*4)
    }
    assert.deepEqual(scan(masked), [])
  }
  for (let i = 0; i < rgba.length; i += 4) rgba[i+2] = rgba[i]
  assert.deepEqual(scan(frame), [])
})
