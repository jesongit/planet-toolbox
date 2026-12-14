import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { decodeTemplates, mergeScan, recognize, recognizeUnlock } from '../src/capture.ts'
import { items } from '../src/model.ts'
import { recordTitle, starTitle } from '../src/starTitle.ts'

const bytes = readFileSync(new URL('../src/capture-templates.bin', import.meta.url))
const templates = decodeTemplates(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength))

test('单字模板可完整拼回全部名称，含窄标点、字母和数字', () => {
  const [names, glyphs] = JSON.parse(bytes.subarray(4, 4 + bytes.readUInt32LE(0)).toString())
  assert.ok(glyphs.length < names.join('').length)
  const patterns = [...templates.words.values()].flat()
  assert.deepEqual(patterns.map(p => p.name).sort(), names.filter(n => Array.from(n).length <= 10).sort())
  for (const name of ['阿咪啦~牌桌', '桃粉翻袖T恤', '雪丽旗鳉', names.find(n => n.startsWith('2027'))]) {
    const { pixels } = patterns.find(p => p.name === name)
    assert.equal(pixels.length, 24 * 24 * Array.from(name).length)
    assert.ok(Math.abs(pixels.reduce((sum, x) => sum + x*x, 0) - 1) < 1e-5)
  }
  assert.throws(() => decodeTemplates(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength - 1)), /不完整/)
})

test('按需合成复用同一向量，全部名称、顺序和 Float32 像素与原始整表解码一致', () => {
  const digest = createHash('sha256')
  for (const list of templates.words.values()) for (const pattern of list) {
    const pixels = pattern.pixels
    assert.equal(pattern.pixels, pixels)
    digest.update(pattern.name).update(pixels)
  }
  assert.equal(digest.digest('hex'), 'a49fcc1cdc23c4a28c8e8ca618c38f75fe435afabddb21c76e4732806e6c819b')
})

test('截图导入只增加进度，重复截图不计新增，不降低星级', () => {
  const scan = { kind: 'creatures', hits: [
    { name: '银鱼', key: 'creatures:1', value: 1 },
    { name: '淡红墨头鱼', key: 'creatures:2', value: 2 },
    { name: '雪丽旗鳉', key: 'creatures:3', value: 3 },
  ] }
  const before = { 'creatures:1': 3, 'creatures:2': 1, 'cooking:4': 4 }
  const result = mergeScan(scan, before)
  assert.match(result.message, /识别到生物 3 个，新增 1 个，升星 1 个/)
  assert.match(result.message, /雪丽旗鳉 3星/)
  assert.deepEqual(result.marks, { ...before, 'creatures:2': 2, 'creatures:3': 3 })
  assert.equal(before['creatures:2'], 1)
  assert.equal(mergeScan(scan, result.marks).changed, false)
  assert.equal(mergeScan({ kind: 'cooking', hits: [{ name: '炒鲜蔬', key: 'cooking:4', value: 1 }] }, before).changed, false)
})

test('录入提示标题和正文各一行，完整结果保留长名单、分组和空结果提示', () => {
  const hits = Array.from({ length: 80 }, (_, i) => ({ name: `图鉴测试物品${i}`, key: `other:${i}`, value: 1 }))
  const regular = mergeScan({ kind: 'other', hits }, {})
  assert.deepEqual(regular.message.split('\n').slice(1), [hits.map(h => h.name).join('、')])
  const cooking = mergeScan({ kind: 'cooking', proficiency: true, hits: hits.map((h, i) => ({ ...h, value: i % 4 + 1 })) }, {})
  assert.equal(cooking.message.split('\n').length, 2)
  assert.match(cooking.message, /完美 4星　图鉴测试物品3、图鉴测试物品7.*熟练 3星.*掌握 2星.*入门 1星.*图鉴测试物品76$/)
  for (const proficiency of [false, true]) {
    assert.match(mergeScan({ kind: 'cooking', hits: [], proficiency }, {}).message, /^[^\n]+\n请[^\n]+$/)
  }
})

test('未显示图鉴标题的画面不允许导入', () => {
  const frame = new ArrayBuffer(8 + 1280 * 720 * 4)
  new Uint32Array(frame, 0, 2).set([1280, 720])
  assert.throws(() => recognize(frame, templates, items), /请打开/)
  assert.throws(() => recognize(frame.slice(0, 64), templates, items), /窗口/)
})

test('杂物只标记正式图鉴对应的竹子，名称模板和问号可读取', () => {
  assert.deepEqual(items.filter(x => x.name === '竹子' && x.max).map(x => x.key), ['other:30109'])
  assert.equal(templates.question.length, 33 * 51)
  assert.ok(templates.words.get(4).some(x => x.name === '雪丽旗鳉'))
})

function banner(recordName) {
  const frame = new ArrayBuffer(8 + 2560 * 1440 * 4)
  new Uint32Array(frame, 0, 2).set([2560, 1440])
  const rgba = new Uint8Array(frame, 8)
  rgba.fill(245)
  function draw(x, y, w, h, pixels, cols, header = false) {
    for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) {
      const v = pixels[Math.floor(j*24/h)*cols + Math.floor(i*cols/w)]
      const start = ((y+j)*2560 + x+i)*4
      if (header ? v < 0 : v > 0) rgba.set(header ? [207,156,30] : [85,70,52], start)
    }
  }
  if (recordName) {
    draw(2047, 399, 115, 32, recordTitle.map(v => v-.5), 96, true)
    draw(2186, 399, 137, 32, starTitle.map(v => v-.5), 96, true)
    const n = Array.from(recordName).length
    draw(2047, 444, Math.round(34.7*n)-3, 32, templates.words.get(n).find(p => p.name === recordName).pixels, 24*n)
    return { frame, rgba, drawStar: i => draw(2056+i*39, 495, 22, 22, templates.unlockStar.map(v => -v), 24) }
  }
  draw(2050, 400, 135, 33, templates.unlockTitle, 96, true)
  draw(2050, 445, 172, 32, templates.words.get(5).find(p => p.name === '美丽月蝶鱼').pixels, 120)
  return { frame, rgba, drawStar: i => draw(2058+i*32, 497, 22, 22, templates.unlockStar.map(v => -v), 24) }
}

function crop(frame) {
  const [width, height] = new Uint32Array(frame, 0, 2), scale = Math.min(width/2560, height/1440)
  const left = Math.floor(width/2 + 660*scale) - 2, top = Math.floor(height/2 - 610*scale) - 2
  const cw = Math.min(width, Math.ceil(width/2 + 1280*scale) + 2) - left
  const ch = Math.ceil(height/2 + 680*scale) + 2 - top
  const packet = new ArrayBuffer(24 + cw*ch*4)
  new Uint32Array(packet, 0, 6).set([width, height, left, top, cw, ch])
  const source = new Uint32Array(frame, 8), target = new Uint32Array(packet, 24)
  for (let y = 0; y < ch; y++) {
    const k = (y+top)*width + left
    target.set(source.subarray(k, k+cw), y*cw)
  }
  return packet
}

test('解锁弹窗只记当前生物，缺失星标或标题时跳过', () => {
  const { frame, rgba, drawStar } = banner()
  const scan = () => recognize(frame, templates, items)
  const automatic = () => recognizeUnlock(crop(frame), templates, items)
  assert.equal(automatic(), undefined)
  assert.throws(scan, /请打开/)
  for (let value = 1; value <= 3; value++) {
    drawStar(value-1)
    assert.deepEqual(automatic(), scan())
    assert.deepEqual(scan().hits, [{ key: 'creatures:41267', name: '美丽月蝶鱼', value }])
  }
  rgba.fill(245, 400*2560*4, 434*2560*4)
  assert.throws(scan, /请打开/)
  assert.equal(automatic(), undefined)
})

test('破纪录弹窗读取完整姓名与当帧星数，三种生物均可从二星升到三星', () => {
  for (const [name,key] of [['波纹扁角叶甲','creatures:44139'], ['马口鱼','creatures:41061'], ['美丽月蝶鱼','creatures:41267']]) {
    const { frame, drawStar } = banner(name)
    const scan = () => recognizeUnlock(crop(frame), templates, items)
    assert.equal(scan(), undefined)
    drawStar(0)
    assert.equal(scan(), undefined)
    for (const value of [2, 3]) {
      drawStar(value-1)
      const expected = { kind: 'creatures', record: true, hits: [{ name, key, value }] }
      assert.deepEqual(scan(), expected)
      assert.deepEqual(recognize(frame, templates, items), expected)
      assert.deepEqual(mergeScan(scan(), { [key]: 1 }).marks, { [key]: value })
      assert.equal(mergeScan(scan(), { [key]: 3 }).changed, false)
    }
    drawStar(3)
    assert.equal(scan(), undefined)
  }
})

test('升星拒绝残缺标题、残缺姓名、断星、非生物、重名及混合弹窗', () => {
  const { frame, rgba, drawStar } = banner('马口鱼')
  const scan = (entries = items, t = templates) => recognizeUnlock(crop(frame), t, entries)
  drawStar(0); drawStar(2)
  assert.equal(scan(), undefined)
  drawStar(1)
  assert.equal(scan().hits[0].value, 3)
  const fish = items.find(i => i.key === 'creatures:41061')
  assert.equal(scan([...items, { ...fish, key: 'creatures:duplicate' }]), undefined)
  assert.equal(scan([{ ...fish, kind: 'furniture' }]), undefined)
  const words = new Map(templates.words), row = words.get(3)
  words.set(3, [...row, { ...row.find(p => p.name === fish.name), name: '另一个' }])
  assert.equal(scan(items, { ...templates, words }), undefined)
  const original = rgba.slice(390*2560*4, 530*2560*4)
  for (const [x, y, w, h] of [[2047,399,115,32], [2186,399,137,32], [2115,444,36,32], [2134,495,11,22]]) {
    for (let j=y; j<y+h; j++) rgba.fill(245, (j*2560+x)*4, (j*2560+x+w)*4)
    assert.equal(scan(), undefined)
    rgba.set(original, 390*2560*4)
  }
  const regular = banner()
  regular.drawStar(0)
  rgba.set(regular.rgba.subarray(400*2560*4, 530*2560*4), 700*2560*4)
  assert.equal(scan(), undefined)
})

test('两个解锁标题同时出现时自动跳过，手动仍只读取首个完整弹窗', () => {
  const { frame, rgba, drawStar } = banner()
  drawStar(0)
  for (const height of [33, 130]) {
    rgba.copyWithin(700*2560*4, 400*2560*4, (400+height)*2560*4)
    assert.equal(recognizeUnlock(crop(frame), templates, items), undefined)
    assert.deepEqual(recognize(frame, templates, items).hits, [{ key: 'creatures:41267', name: '美丽月蝶鱼', value: 1 }])
  }
})

test('局部帧拒绝短包、越界、缺失采样区域、错误长度、同名与手动帧', () => {
  const { frame, drawStar } = banner()
  drawStar(0)
  const packet = crop(frame), run = input => recognizeUnlock(input, templates, items)
  assert.equal(run(packet).hits[0].name, '美丽月蝶鱼')
  for (const input of [null, new ArrayBuffer(0), packet.slice(0, 23), packet.slice(0, -1), frame]) assert.equal(run(input), undefined)
  for (const [index, value] of [[0, 799], [1, 449], [2, 1999], [3, 220], [4, 0xffffffff], [5, 0], [0, 0xffffffff], [2, 1900], [3, 75]]) {
    const copy = packet.slice(0)
    new DataView(copy).setUint32(index*4, value, true)
    assert.equal(run(copy), undefined)
  }
  const duplicate = { ...items.find(i => i.name === '美丽月蝶鱼'), key: 'creatures:duplicate' }
  assert.equal(recognizeUnlock(packet, templates, [...items, duplicate]), undefined)
})

test('自动解锁只读取右侧区域，等比居中缩放结果与手动一致', () => {
  const { frame, drawStar } = banner()
  drawStar(0)
  const src = new Uint32Array(frame, 8)
  for (const [width, height] of [[2554,1486],[2244,1264],[1920,1080],[1280,720],[2560,1080],[3840,2160]]) {
    const scaled = new ArrayBuffer(8+width*height*4), ratio = Math.min(width/2560, height/1440)
    new Uint32Array(scaled, 0, 2).set([width,height])
    const dst = new Uint32Array(scaled,8)
    dst.fill(0xfff5f5f5)
    let hits = 0
    // Either neighbour is a valid choice at a nearest-neighbour tie. Test both phases.
    for (const pixel of [Math.floor, x => Math.ceil(x)-1]) {
      for (let y = 0; y < height; y++) {
        const sy = pixel((y+.5-height/2)/ratio+720)
        if (sy < 398 || sy > 523) continue
        for (let x = width>>1; x < width; x++) {
          const sx = pixel((x+.5-width/2)/ratio+1280)
          if (sx < 2560) dst[y*width+x] = src[sy*2560+sx]
        }
      }
      const auto = recognizeUnlock(crop(scaled), templates, items)
      let manual
      try { manual = recognize(scaled, templates, items) } catch (error) { assert.match(error.message, /请打开/) }
      assert.deepEqual(auto, manual, `${width}×${height}`)
      if (auto) {
        assert.deepEqual(auto.hits, [{ key: 'creatures:41267', name: '美丽月蝶鱼', value: 1 }])
        hits++
      }
    }
    assert.ok(hits > 0, `${width}×${height}`)
  }
})
