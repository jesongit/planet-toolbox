import assert from 'node:assert/strict'
import { test } from 'node:test'
import { spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { scanProfile } from '../src/profile-scan.ts'
import { recognizeShopListing } from '../src/shop-listing.ts'
import templates from '../src/shop-listing-templates.json' with { type: 'json' }

const market = JSON.parse(readFileSync(new URL('../offline/data/market.json', import.meta.url))).shop
test('商店识别商品身份、名称与售价符合离线市场目录', () => {
  assert.equal(templates.items.length, 873)
  for (const [id, name, price] of templates.items) {
    assert.equal(name, market[id].name)
    assert.equal(price, market[id].price)
  }
  assert.equal(recognizeShopListing(new ArrayBuffer(7)), undefined)
  const frame = new ArrayBuffer(8 + 1280*720*4)
  new Uint32Array(frame, 0, 2).set([1280,720])
  assert.equal(recognizeShopListing(frame), undefined)
})

// Set SHOP_SHOTS to the local 星笺工具箱 pictures directory. No frames written to disk.
function frame(file, width, quality = 0) {
  const result = spawnSync('python', ['-B','-c', `
from pathlib import Path
from PIL import Image
from io import BytesIO
import struct, sys
image = Image.open(next(Path(sys.argv[1]).glob(sys.argv[2]))).convert('RGB')
w, quality = map(int,sys.argv[3:])
if w: image = image.resize((w,round(w*9/16)), Image.Resampling.LANCZOS)
if quality:
    data = BytesIO()
    image.save(data, 'JPEG', quality=quality)
    image = Image.open(data)
sys.stdout.buffer.write(struct.pack('<II',*image.size)+image.convert('RGBA').tobytes())
`, process.env.SHOP_SHOTS, file, String(width), String(quality)], { maxBuffer: 32*1024*1024 })
  assert.equal(result.status, 0, result.stderr.toString())
  return result.stdout.buffer.slice(result.stdout.byteOffset, result.stdout.byteOffset + result.stdout.length)
}
const grocery = [60796,61051,2000050,2000051,2000052,75000,87000,25049]
const fixtures = [
  ['自动上架格连商店/备忘所需.png','备忘所需',[]],
  ['自动上架格连商店/*170903*.png','杂货小物',grocery],
  ['自动上架格连商店/*170906*.png','缤纷园艺',[30212,30213,120136,120038,120052,120094,120006,120066,120150]],
  ['自动上架格连商店/*170911*.png','缤纷园艺',[120094,120006,120066,120150,120122,120108,50354,120080,50358,50356]],
  ['自动上架格连商店/*170914*.png','星球建设',[2038,2085,2089,2080,1767,1881,1949,2166,1957,140018]],
  ['商店购买/1 *.png','杂货小物',grocery],
  ['商店购买/2 *.png'], ['商店购买/3 *.png'], ['植物图鉴/*093031*.png'],
]
for (const [file,tab,ids] of fixtures) test(file, { skip: !process.env.SHOP_SHOTS }, () => {
  const expected = tab && { tab, items: ids.map(itemId => ({itemId, name: market[itemId].name, price: market[itemId].price})) }
  if (file.includes('170906')) {
    for (const item of expected.items.slice(0, 3)) item.slots = 2
  }
  for (const [width, quality] of [[0,0],[1920,0],[1600,0],[1366,0],[1280,85],[1152,0],[1024,80]]) {
    const scan = recognizeShopListing(frame(file, width, quality))
    assert.deepEqual(scan, expected, `${file} ${width} Q${quality}`)
  }
})

test('同宽同价的肉和蛋按各自卡片取样，下一帧重新识别', { skip: !process.env.SHOP_SHOTS }, () => {
  const original = frame(fixtures[1][0], 0)
  const changed = original.slice(0), pixels = new Uint32Array(changed, 8)
  // Copy just the name of the fourth card over the third. Both cost 10.
  for (let y = 455; y < 492; y++) {
    const row = y*2244
    pixels.copyWithin(row+1708, row+1989, row+2037)
  }
  const before = recognizeShopListing(original)
  const expected = before.items.filter(item => item.itemId !== 2000050).map(item =>
    item.itemId === 2000051 ? { ...item, slots: 2 } : item)
  assert.deepEqual(recognizeShopListing(changed), { tab: before.tab, items: expected })
  assert.deepEqual(recognizeShopListing(original), before)
})

test('异价、遮挡和滚动裁切仅跳过受影响商品', { skip: !process.env.SHOP_SHOTS }, () => {
  const buffer = frame(fixtures[1][0], 0)
  const pixels = new Uint32Array(buffer, 8), stride = 2244
  // Replace the 140 price with the actual 180 price from the adjacent card.
  for (let y = 500; y < 540; y++) {
    const row = y*stride
    pixels.copyWithin(row+1110, row+1391, row+1511)
  }
  // Hide the only distinguishing character of the gift box variant.
  for (let y = 782; y < 812; y++) pixels.fill(0xffcae5e6, y*stride+2079, y*stride+2110)
  const ids = () => recognizeShopListing(buffer).items.map(i => i.itemId)
  assert.deepEqual(ids(), grocery.slice(1,-1))
  pixels.copyWithin(239*stride, 360*stride)
  pixels.fill(0, (1264-121)*stride)
  assert.deepEqual(ids(), grocery.slice(4,-1))
})

test('手机与星空码页的 UID 一致，取消黄色选中或遮挡时不录入', { skip: !process.env.SHOP_SHOTS }, () => {
  const menu = frame('用户信息录入/昵称*.png', 0)
  const code = frame('用户信息录入/必须*.png', 0)
  const one = scanProfile(menu), two = scanProfile(code)
  assert.ok(one?.pixels?.length > 0 && one.uid.length === 9)
  assert.ok(two?.starCode?.length === 8 && one.uid === two.uid)
  assert.equal(recognizeShopListing(menu), undefined)
  assert.equal(recognizeShopListing(code), undefined)
  const pixels = new Uint32Array(code, 8)
  for (let y = 262; y < 280; y++) pixels.fill(0xff404040, y*2244+1165, y*2244+1398)
  assert.equal(scanProfile(code), undefined)
  const phone = new Uint32Array(menu, 8)
  for (let y = 264; y < 291; y++) phone.fill(0xffeeeeee, y*2244+312, y*2244+325)
  assert.ok(scanProfile(menu)?.error)
})
