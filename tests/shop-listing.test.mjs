import assert from 'node:assert/strict'
import { test } from 'node:test'
import { spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { publishListing } from '../src/shop-publish.ts'
import { createManualCapture, publishOnce } from '../src/manual-capture.ts'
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
  ['*20261222-135935-136.png','服饰家居',[60895]],
  ['*20261222-135943-406.png','服饰家居',[1572]],
  ['*20261222-142249-413.png','服饰家居',[1619]],
  ['*20261222-142841-343.png','服饰家居',[1547]],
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

test('持续录入园艺两页，缩放、压缩、滚动重叠和翻回时只上架新商品', { skip: !process.env.SHOP_SHOTS }, async () => {
  const submitted = [], reports = []
  const profile = { nick: '测试', starCode: 'ABCD1234', uid: '0001' }
  const pages = [[2, 0, 0], [2, 1280, 85], [3, 1024, 80], [2, 1600, 0], [3, 0, 0]]
  const capture = createManualCapture({
    available: () => true,
    run: async (token, current, task) => {
      const [index, width, quality] = pages[token - 1]
      const scan = recognizeShopListing(frame(fixtures[index][0], width, quality))
      assert.ok(current() && scan)
      return publishOnce(task, scan, profile, async (_, ids) => submitted.push(ids))
    },
    report: text => reports.push(text),
    finish: async () => {},
  })
  for (let i = 1; i <= pages.length; i++) await capture.receive(i, 1)
  assert.deepEqual(submitted, [[50354,120080,50358,50356]])
  assert.equal(reports.length,2)
  assert.match(reports[0], /常驻商品/)
  assert.match(reports[1], /^已上架 4 种商品/)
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

test('展品仅提交当前商品，遮挡、错价和类别冲突均不提交', { skip: !process.env.SHOP_SHOTS }, async () => {
  const profile = { nick: '测试', uid: '012345678', starCode: 'ABCD9876' }
  const calls = []
  const submit = (...args) => calls.push(args)
  const displays = fixtures.filter(([, tab]) => tab === '服饰家居')
  const shots = displays.map(([file]) => frame(file, 0))
  for (const [index, original] of shots.entries()) {
    assert.equal(scanProfile(original), undefined)
    const scan = recognizeShopListing(original)
    const [id] = displays[index][2]
    assert.ok((await publishListing(scan, profile, submit)).includes(market[id].name))
    assert.deepEqual(calls.pop(), [profile, [id], market[id].name])
    const other = new Uint32Array(shots[index === 0 ? 1 : 0], 8)
    for (const [x, y, w, h, swap] of [
      [1793, 867, 84, 42], [1793, 980, 252, 42], [1838, 760, 42, 55], [1990, 867, 110, 42],
      [1990, 867, 110, 42, true], [1793, 980, 252, 42, true], [index ? 2003 : 1835, 980, 42, 42],
    ]) {
      const changed = original.slice(0), pixels = new Uint32Array(changed, 8)
      for (let j = y; j < y+h; j++) {
        const start = j*2560+x
        if (swap) pixels.set(other.subarray(start, start+w), start)
        else pixels.fill(0xff303030, start, start+w)
      }
      const result = recognizeShopListing(changed)
      if (result) await publishListing(result, profile, submit)
      assert.equal(calls.length, 0, [index, x, y, swap].join(','))
    }
  }
})

test('浅色展板不延长商品名，额外文字和被遮住的末字不能按前缀上架', { skip: !process.env.SHOP_SHOTS }, () => {
  const original = frame('*20261222-142249-413.png', 0)
  const expected = { tab: '服饰家居', items: [{ itemId: 1619, name: '晶石收藏柜', price: 1180 }] }
  for (const mode of ['展板', '多一个字', '遮住末字']) {
    const changed = original.slice(0), pixels = new Uint32Array(changed, 8)
    for (let y = 765; y < 811; y++) {
      const row = y*2560
      pixels.fill(0xfff0faff, row+1964, row+2140)
      if (mode === '多一个字') pixels.copyWithin(row+1964, row+1922, row+1964)
      if (mode === '遮住末字') pixels.fill(0xfff0faff, row+1922, row+1964)
    }
    assert.deepEqual(recognizeShopListing(changed), mode === '展板' ? expected : { tab: '服饰家居', items: [] }, mode)
  }
})

test('展品名称中的高光不能代替缺失的字形', { skip: !process.env.SHOP_SHOTS }, () => {
  const original = frame('*20261222-142841-343.png', 0)
  for (const color of [0xffffffff, 0xffd9faff]) {
    const changed = original.slice(0), pixels = new Uint32Array(changed, 8)
    // 盖住「芒」字，保留其余五字、右端边界、购买按钮和原价。
    for (let y = 765; y < 811; y++) pixels.fill(color, y*2560+1796, y*2560+1838)
    assert.deepEqual(recognizeShopListing(changed), { tab: '服饰家居', items: [] })
  }
})
