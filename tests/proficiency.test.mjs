import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { cookingScan, decodeCooking } from '../src/proficiency.ts'
import { mergeScan } from '../src/capture.ts'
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
  assert.match(result.message, /新增 0 道，升星 1 道/)
  assert.match(result.message, /完美 4星　蒸海鲜/)
  assert.equal(result.marks[scan.hits[0].key], 4)
  assert.equal(mergeScan(scan, result.marks).changed, false)
  for (let y = 679; y < 735; y++) gray.fill(0, y*2560+170, y*2560+290)
  assert.deepEqual(cookingScan(gray, gold, templates, items).hits.map(x => x.name), ['炒蟹贝'])
})
