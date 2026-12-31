import { captureParts, inspectUnlock } from '../src/capture.ts'
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { decodeTemplates, mergeScan, recognize, recognizeUnlock } from '../src/capture.ts'
import { items } from '../src/model.ts'
import { items as candidates } from '../src/recognition-items.ts'
import { radiantTitle, radiantLetters, recordTitle, starTitle } from '../src/starTitle.ts'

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
  assert.deepEqual(result.message.split('\n'), [
    '已录入生物 2 个　新增 雪丽旗鳉 3星　·　升星 淡红墨头鱼 2星',
    '未录入 1 个　已有 银鱼 1星（保留3星）',
  ])
  assert.deepEqual(result.entries.map(entry => entry.key), ['creatures:3', 'creatures:2'])
  assert.deepEqual(mergeScan(scan, result.marks).entries, [])
  assert.match(result.message, /雪丽旗鳉 3星/)
  assert.deepEqual(result.marks, { ...before, 'creatures:2': 2, 'creatures:3': 3 })
  assert.equal(before['creatures:2'], 1)
  assert.equal(mergeScan(scan, result.marks).changed, false)
  assert.equal(mergeScan({ kind: 'cooking', hits: [{ name: '炒鲜蔬', key: 'cooking:4', value: 1 }] }, before).changed, false)
})

test('全部录入只显示一行，完整保留长名单、分组和空结果提示', () => {
  const hits = Array.from({ length: 80 }, (_, i) => ({ name: `图鉴测试物品${i}`, key: `other:${i}`, value: 1 }))
  const regular = mergeScan({ kind: 'other', hits }, {})
  assert.equal(regular.message, '已录入杂物 80 个　新增 ' + hits.map(h => h.name).join('、'))
  const cooking = mergeScan({ kind: 'cooking', proficiency: true, hits: hits.map((h, i) => ({ ...h, value: i % 4 + 1 })) }, {})
  assert.equal(cooking.message.split('\n').length, 1)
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

test('同名竹子在植物和杂物图鉴独立保存，全部正式植物均有名称模板', () => {
  assert.deepEqual(items.filter(x => x.name === '竹子' && x.max).map(x => x.key).sort(), ['other:30109', 'other:50270'])
  const plants = items.filter(x => x.max && (x.kind === 'crops' || x.kind === 'flowers' || x.section === 'plants'))
  assert.equal(plants.length, 202)
  for (const { name } of plants) assert.ok(templates.words.get(Array.from(name).length)?.some(x => x.name === name), name)
  assert.equal(templates.question.length, 33 * 51)
  assert.ok(templates.words.get(4).some(x => x.name === '雪丽旗鳉'))
})

function grid(title, name, x, centerY = 500) {
  const frame = new ArrayBuffer(8 + 2560*1440*4)
  new Uint32Array(frame, 0, 2).set([2560, 1440])
  const rgba = new Uint8Array(frame, 8)
  rgba.fill(245)
  const paint = (u, v, rgb) => rgba.set(rgb, ((v+centerY)*2560+x+u)*4)
  function label(text, left, top) {
    const n = text.length, w = Math.round(n*34.7)-3
    const pixels = templates.words.get(n).find(p => p.name === text).pixels
    for (let j=0;j<32;j++) for (let i=0;i<w;i++) {
      if (pixels[Math.floor((j+.5)*24/32)*24*n+Math.floor((i+.5)*24*n/w)] > 0) paint(left+i,top+j,[85,70,52])
    }
  }
  label(title,190-x,45-centerY)
  label(name,-Math.floor((Math.round(name.length*34.7)-3)/2),-16)
  // Recipe cards need affirmative icon and base evidence in addition to text.
  function dish(dx = 0, color = true, intact = true) {
    for (let u = -122; u <= 122; u++) {
      const edge = 67 + Math.round(32 * (Math.abs(u)/115)**3)
      for (let v = 55; v <= 194; v++) {
        let rgb = [245,245,245]
        if (v >= edge && (intact || u < 80)) rgb = [190,201,210]
        if (v > 115 && Math.abs(u) < 55) rgb = color ? [218,136,45] : [160,160,160]
        paint(dx+u,-v,rgb)
      }
    }
  }
  if (title === '菜肴') dish()
  function lock(top = title === '菜肴' ? -112 : -94) {
    if (title === '菜肴') {
      for (let u = -122; u <= 122; u++) for (let v = 55; v <= 194; v++) paint(u,-v,[235,235,235])
    }
    templates.question.forEach((v,i) => {
      const shade = Math.min(255, Math.max(0,Math.round(235+500*v)))
      paint(104+i%33, top+Math.floor(i/33), [shade,shade,shade])
    })
  }
  return { frame, paint, label, dish, lock, scan: () => recognize(frame, templates, items) }
}

test('菜肴底座缺角、图标灰暗、问号遮挡和图文冲突都不增删', () => {
  const card = grid('菜肴', '卡拉红汁炖肉', 1809)
  const key = items.find(i => i.name === '卡拉红汁炖肉').key
  const skip = () => {
    const scan = card.scan()
    assert.deepEqual(scan, { kind: 'cooking', hits: [] })
    assert.deepEqual(mergeScan(scan, { [key]: 3 }).marks, { [key]: 3 })
  }
  card.dish(0, true, false)
  skip()
  card.dish(0, false, true)
  skip()
  card.lock()
  assert.equal(card.scan().locked[0].key, key)
  for (let u = 80; u < 140; u++) for (let v = -125; v < -55; v++) card.paint(u,v,[70,50,100])
  skip()
  card.lock()
  for (let u = -40; u < 40; u++) for (let v = -190; v < -130; v++) card.paint(u,v,[209,95,42])
  skip()
})

test('竹香苹果冰解锁后仍有角标，须有彩色菜肴、左弧和下沿渐变', () => {
  const name = '竹香苹果冰', card = grid('菜肴', name, 702)
  const key = items.find(i => i.name === name).key
  card.dish(0, true, false)
  for (let u = 88; u <= 140; u++) for (let v = 76; v <= 118; v++) card.paint(u,-v,[65,43,33])
  assert.deepEqual(card.scan().hits, [])
  for (let u = -40; u < 80; u++) {
    const edge = 67 + Math.round(32 * (u/115)**3)
    for (let v = edge; v <= 108; v++) {
      const shade = 163 + v - edge
      card.paint(u,-v,[shade,shade,shade])
    }
  }
  const scan = card.scan()
  assert.deepEqual(scan.hits, [{ key, name, value: 1 }])
  assert.equal(mergeScan(scan, { [key]: 3 }).marks[key], 3)
})

test('特殊角标匹配内弧和底色，报告未解锁但保留旧星级，色差和直边不能代替内弧', () => {
  const name = '卡拉红汁炖肉', card = grid('菜肴', name, 1809)
  const key = items.find(i => i.name === name).key
  for (const [curve, color] of [[true,true], [false,true], [true,false]]) {
    for (let u = -122; u <= 140; u++) for (let v = 50; v <= 210; v++) {
      const edge = curve ? 69 + Math.round(10*((u-35)/47)**2) : 73
      const rgb = u >= 86 && v > 74 && v < 114 ? [70,42,72] :
        v < edge ? [245,245,229] : color ? [235,233,213] : [235,233,229]
      card.paint(u,-v,rgb)
    }
    const scan = card.scan()
    assert.deepEqual(scan.hits, [])
    assert.equal(scan.locked, undefined)
    const result = mergeScan(scan, { [key]: 3 })
    assert.equal(result.changed, false)
    assert.equal(result.marks[key], 3)
    if (curve && color) {
      assert.deepEqual(scan.notched, [{ key, name }])
      assert.match(result.message, /未解锁，保留原记录　卡拉红汁炖肉/)
    } else assert.equal(scan.notched, undefined)
  }
})

test('谷物粥须有同排常规菜谱佐证，只录常规编号，不录秘制或清除同名项', () => {
  const card = grid('菜肴','谷物粥',334)
  const matches = () => card.scan().hits.filter(h => h.name === '谷物粥')
  assert.deepEqual(matches(), [])
  card.label('果蔬沙拉', 369-68, -16)
  card.dish(369)
  assert.deepEqual(matches(), [])
  card.label('乡野粥', 737-50, -16)
  card.dish(737)
  assert.deepEqual(matches(), [{ key:'cooking:2110030', name:'谷物粥', value:1 }])
  card.lock()
  assert.deepEqual(matches(), [])
  assert.equal(card.scan().locked, undefined)
})

test('明确未解锁时只清除当前图鉴对应记录，纯清除也保存并提示，重复扫描不再清除', () => {
  for (const [title, name, x] of [['家具', '向日葵茶几', 1781], ['菜肴', '满满大烩菜', 1809], ['植物', '竹子', 306], ['服饰', '星野之境礼服裙', 1412]]) {
    const card = grid(title, name, x)
    const { key } = card.scan().hits[0]
    card.lock()
    const scan = card.scan()
    assert.deepEqual(scan.locked, [{ name, key }])
    const other = { 'other:30109': 1, 'creatures:41001': 4 }
    const current = { ...other, [key]: title === '菜肴' ? 3 : 1 }
    const result = mergeScan(scan, current)
    assert.deepEqual(result.marks, other)
    assert.ok(current[key])
    assert.equal(result.changed, true)
    assert.deepEqual(result.removed, [key])
    assert.match(result.message, /^已录入.+ 0 个\n未录入 1 个　未解锁，已清除 1 个/)
    assert.deepEqual(result.entries, [])
    assert.ok(result.message.includes(`已清除 1 个　${name}`))
    const repeat = mergeScan(scan, result.marks)
    assert.equal(repeat.changed, false)
    assert.equal(repeat.message.split('\n')[1], `未录入 1 个　未解锁 ${name}`)
  }
})

test('问号错位、被遮挡或同帧有解锁证据时不清除，烹饪熟练度不触发纠错', () => {
  for (const [y, top] of [[500, -130], [1396, -94], [290, -94]]) {
    const card = grid('家具', '向日葵茶几', 1781, y)
    card.lock(top)
    assert.deepEqual(card.scan(), { kind: 'furniture', hits: [] })
  }
  const entry = { key: 'cooking:1', name: '菜肴甲' }, current = { [entry.key]: 4 }
  for (const scan of [{ hits: [{ ...entry, value: 1 }] }, { hits: [], proficiency: true }]) {
    const result = mergeScan({ kind: 'cooking', locked: [entry], ...scan }, current)
    assert.deepEqual(result.marks, current)
    assert.equal(result.changed, false)
  }
})

test('加粗只覆盖新增组，保留组内全部熟练度，不影响升星或未录入内容', () => {
  const added = '新增 完美 4星　时鱼汤　·　入门 1星　炒鲜蔬'
  const prefix = '已录入菜肴熟练度 3 道　'
  const tail = '　·　升星 熟练 3星　菜汤'
  assert.deepEqual(captureParts(prefix + added + tail), [prefix, added, tail])
  assert.deepEqual(captureParts(prefix + added), [prefix, added, ''])
  for (const line of ['已录入生物 1 个　升星 银鱼 2星', '未录入 1 个　已有 银鱼', '上架结果　新增 商品']) {
    assert.deepEqual(captureParts(line), [line, '', ''])
  }
})

test('新增和升星独占第一行，清除与未标记的未解锁条目列在第二行', () => {
  const scan = { kind: 'creatures', hits: [{ key: 'a', name: '银鱼', value: 1 }, { key: 'b', name: '黑鱼', value: 2 }],
    locked: [{ key: 'c', name: '红衫鱼' }, { key: 'd', name: '写鲤' }] }
  const result = mergeScan(scan, { b: 1, c: 2, e: 4 })
  assert.deepEqual(result.marks, { a: 1, b: 2, e: 4 })
  assert.deepEqual(result.message.split('\n'), [
    '已录入生物 2 个　新增 银鱼 1星　·　升星 黑鱼 2星',
    '未录入 2 个　未解锁，已清除 1 个　红衫鱼　·　未解锁 写鲤',
  ])
  assert.deepEqual(result.entries.map(entry => entry.key), ['a', 'b'])
  assert.deepEqual(result.removed, ['c'])
})

test('图鉴顶栏和底部浮层挡住问号时，即使名称完整也不能录入', () => {
  for (const [title, name, x, y] of [
    ['家具', '向日葵茶几', 1781, 1396], ['家具', '星空街展台', 2150, 1396],
    ['家具', '夜市折叠方桌', 1781, 1410], ['家具', '大理石方桌', 2150, 1410],
    ['家具', '粉红工具箱', 306, 1396], ['服饰', '栖梦恐龙睡衣', 306, 1396],
    ['植物', '番茄', 334, 1370], ['菜肴', '炒鲜蔬', 1809, 1396],
    ['杂物', '竹子', 2150, 1396], ['菜肴', '炒鲜蔬', 1071, 292],
    ['家具', '粉红工具箱', 1043, 1422],
  ]) {
    assert.equal(grid(title, name, x).scan().hits[0]?.name, name)
    assert.deepEqual(grid(title, name, x, y).scan().hits, [], `${name} @ ${x},${y}`)
  }
})

test('底部中间列、无收集度的左列和含单横笔画的完整名称仍可录入', () => {
  for (const [title, name, x, y] of [
    ['家具', '画室书桌', 675, 1410], ['家具', '十合一工具架', 306, 791],
    ['杂物', '碎石', 306, 1285], ['植物', '芒果树', 306, 1285],
    ['服饰', '小星苗玩偶服', 1412, 1285], ['菜肴', '炒鲜蔬', 1071, 350],
  ]) {
    const card = grid(title, name, x, y)
    assert.equal(card.scan().hits[0]?.name, name)
    card.lock()
    assert.deepEqual(card.scan().hits, [])
  }
})

test('植物区分两种网格、同名材料、非正式名称和可见名称旁的问号', () => {
  for (const [name, x, kind] of [['番茄',334,'crops'],['白百合',334,'flowers'],['香菇',306,'other'],['竹子',306,'other']]) {
    const card = grid('植物', name, x)
    const item = items.find(i => i.name === name && i.kind === kind && (kind !== 'other' || i.section === 'plants'))
    assert.deepEqual(card.scan(), { kind: 'plants', hits: [{ key: item.key, name, value: 1 }] })
    card.lock()
    assert.deepEqual(card.scan().hits, [])
  }
  assert.equal(grid('杂物', '竹子', 306).scan().hits[0].key, 'other:30109')
  assert.deepEqual(grid('植物', '竹子', 334).scan().hits, [])
  assert.deepEqual(grid('植物', '粉红工具箱', 306).scan().hits, [])
})

test('家具全角引号保留后缀，缺引号、截断和问号不得录入', () => {
  for (const name of ['“庆祝开业”沙发', '“博古通今”椅']) {
    const card = grid('家具', '红衫鱼', 306)
    const pattern = templates.quoted.find(p => p.name === name)
    const width = Math.round((name.length - .5)*34.7) - 2, left = 8 - (width >> 1)
    for (let j = 0; j < 32; j++) for (let i = 0; i < width; i++) {
      const cols = 24*name.length
      const ink = pattern.pixels[Math.floor((j+.5)*24/32)*cols + Math.floor((i+.5)*cols/width)] > 0
      card.paint(left+i, j-16, ink ? [85,70,52] : [245,245,245])
    }
    assert.deepEqual(card.scan().hits.map(h => h.name), [name])
    const original = card.frame.slice(0)
    for (const start of [0, width-24]) {
      for (let j = -16; j < 16; j++) for (let i = start; i < start+16; i++) card.paint(left+i,j,[245,245,245])
      assert.deepEqual(card.scan().hits, [])
      new Uint8Array(card.frame).set(new Uint8Array(original))
    }
    card.lock()
    assert.deepEqual(card.scan().hits, [])
  }
})

test('海岸生物同名须同排至少两个独立邻格吻合，孤立、错行、冲突和问号不写', () => {
  const card = grid('生物', '胜利黎明蟹', 703)
  function add(dx, name, dy = 0) {
    if (name) card.label(name, dx - Math.floor((Math.round(name.length * 34.7) - 3) / 2), dy - 16)
    for (let y = -6; y <= 6; y++) for (let x = -5; x <= 5; x++) card.paint(dx+x,dy+y-49,[255,225,110])
  }
  const crab = () => card.scan().hits.filter(h => h.name === '胜利黎明蟹')
  add(0)
  assert.deepEqual(crab(), [])
  add(368, '美人虾')
  add(737, '汉堡贝', 390)
  assert.deepEqual(crab(), [])
  add(737, '汉堡贝')
  assert.deepEqual(crab(), [{ name:'胜利黎明蟹', key:'creatures:43036', value:1 }])
  add(-369, '寄居蟹')
  assert.deepEqual(crab(), [])
  card.lock()
  assert.equal(card.scan().locked, undefined)
})

test('生物空白星级区按未解锁报告，残星跳过，有完整问号才清除原进度', () => {
  const name = '红衫鱼', key = items.find(i => i.name === name).key
  const card = grid('生物', name, 334)
  const empty = card.scan()
  assert.deepEqual(empty.unrated, [{ name, key }])
  assert.match(mergeScan(empty, {}).message, /未录入 1 个　未解锁/)
  assert.equal(mergeScan(empty, { [key]: 4 }).marks[key], 4)
  card.lock()
  assert.deepEqual(mergeScan(card.scan(), { [key]: 4 }).removed, [key])
  card.paint(16, -49, [255,225,110])
  assert.deepEqual(card.scan(), { kind: 'creatures', hits: [] })
})

test('仅手动完整 MAX 记焕彩，缺字、问号、纯色横条跳过，普通星不覆盖焕彩', () => {
  const card = grid('生物','红衫鱼',334)
  const gold = [255,225,110], dark = [91,70,48]
  function badge(letters, shift = 0) {
    for (let j=-17;j<=15;j++) for (let i=-50;i<=46;i++) {
      const m = Math.abs(i+27), a = Math.abs(i), cross = Math.abs(i-24)
      const ink = (letters.includes('M') && (Math.abs(m-10-j/5)<4 || Math.abs(m-3+j/3)<3)) ||
        (letters.includes('A') && (Math.abs(a-5-j/3)<4 || (j>=3 && j<=6 && a<7))) ||
        (letters.includes('X') && Math.abs(cross-Math.abs(j)*.7)<4)
      card.paint(i,j-51+shift,Math.abs(j)<=10 && (ink || letters==='solid') ? gold : dark)
    }
  }
  for (const text of ['MA','AX','MX','solid','']) {
    badge(text)
    assert.deepEqual(card.scan().hits, [], text)
  }
  for (const text of ['MA','AX','MX','solid','MAX']) {
    badge(text, -8)
    assert.deepEqual(card.scan().hits.map(h => h.value), text === 'MAX' ? [4] : [])
  }
  badge('MAX')
  const scan = card.scan(), item = items.find(i => i.name === '红衫鱼')
  assert.deepEqual(scan.hits, [{ name: item.name, key: item.key, value: 4 }])
  const result = mergeScan(scan, { [item.key]: 3 })
  assert.match(result.message, /红衫鱼 焕彩/)
  assert.equal(result.marks[item.key], 4)
  card.lock()
  assert.deepEqual(card.scan().hits, [])
  for (const [value, offsets] of [[1,[0]],[2,[-16,16]],[3,[-32,0,32]]]) {
    const regular = grid('生物','红衫鱼',334)
    for (const dx of offsets) for (let y=-6;y<=6;y++) for (let x=-5;x<=5;x++) regular.paint(dx+x,y-49,gold)
    assert.equal(regular.scan().hits[0].value, value)
    assert.equal(mergeScan(regular.scan(), result.marks).marks[item.key], 4)
  }
})

function banner(recordName, unlockName = '美丽月蝶鱼', radiant = false) {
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
  draw(2050, 400, 135, 33, radiant ? radiantTitle.map(v => v-.5) : templates.unlockTitle, 96, true)
  const n = Array.from(unlockName).length
  draw(2050, 445, Math.round(34.7*n)-2, 32, templates.words.get(n).find(p => p.name === unlockName).pixels, 24*n)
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

test('纱钩蛾翅膀与解锁标题相连时仍识别一星，星标缺失不录入', () => {
  const { frame, rgba, drawStar } = banner(undefined, '纱钩蛾')
  for (let y = 400; y < 518; y++) rgba.fill(75, (y*2560+1970)*4, (y*2560+2040)*4)
  assert.equal(inspectUnlock(crop(frame), templates, items), 'unresolved')
  drawStar(0)
  const expected = { kind: 'creatures', hits: [{ name: '纱钩蛾', key: 'creatures:44078', value: 1 }] }
  assert.deepEqual(inspectUnlock(crop(frame), templates, items), expected)
  assert.deepEqual(recognize(frame, templates, items), expected)
})

test('焕彩个体要求专用标题、唯一生物和完整金色 MAX，裁切与整帧结果一致', () => {
  function render({ name = '波纹扁角叶甲', omit, gold = true, radiant = true } = {}) {
    const { frame, rgba } = banner(undefined, name, radiant)
    radiantLetters.forEach((mask, index) => {
      const x = [2076, 2113, 2141][index], w = index ? 28 : 37
      for (let j = 0; j < 30; j++) for (let i = 0; i < w; i++) {
        const ink = omit !== index && mask[Math.floor(j*24/30)*24 + Math.floor(i*24/w)]
        rgba.set(ink ? (gold ? [255,226,95] : [245,245,245]) : [85,70,52], ((496+j)*2560+x+i)*4)
      }
    })
    return frame
  }
  const frame = render(), expected = { kind: 'creatures', radiant: true, hits: [{ name: '波纹扁角叶甲', key: 'creatures:44139', value: 4 }] }
  assert.deepEqual(inspectUnlock(crop(frame), templates, items), expected)
  assert.deepEqual(recognize(frame, templates, items), expected)
  assert.equal(inspectUnlock(crop(render({ name: '美丽月蝶鱼' })), templates, items).hits[0].value, 4)
  for (const options of [{ omit: 0 }, { omit: 1 }, { omit: 2 }, { gold: false }, { radiant: false }, { name: '瘦小水稻' }]) {
    assert.equal(inspectUnlock(crop(render(options)), templates, items), 'unresolved')
  }
  const ordinary = banner(undefined, '波纹扁角叶甲', true)
  for (let i = 0; i < 3; i++) ordinary.drawStar(i)
  assert.equal(inspectUnlock(crop(ordinary.frame), templates, items), 'unresolved')
})

test('无星标植物弹窗按唯一正式条目解锁，保留原植株键，拒绝升星和跨类重名', () => {
  for (const name of ['瘦小水稻', '白百合', '银杏树', '香菇']) {
    const item = items.find(i => i.name === name)
    if (name === '瘦小水稻') assert.equal(item.key, 'crops:120033')
    const { frame } = banner(undefined, name)
    const scan = { kind: 'plants', hits: [{ name, key: item.key, value: 1 }] }
    assert.deepEqual(recognizeUnlock(crop(frame), templates, items), scan)
    assert.deepEqual(recognize(frame, templates, items), scan)
    for (const max of [0, 1]) {
      const namesake = { name, key: 'furniture:duplicate', kind: 'furniture', max }
      assert.equal(recognizeUnlock(crop(frame), templates, [...items, namesake]), undefined)
    }
    assert.equal(recognizeUnlock(crop(frame), templates, [{ ...item, max: 0 }]), undefined)
  }
  const { frame } = banner(undefined, '竹子')
  assert.equal(inspectUnlock(crop(frame), templates, items), 'unresolved')
  assert.equal(recognizeUnlock(crop(frame), templates, items), undefined)
  assert.throws(() => recognize(frame, templates, items), /请打开/)
  const promotion = banner('瘦小水稻')
  promotion.drawStar(0)
  promotion.drawStar(1)
  assert.equal(recognizeUnlock(crop(promotion.frame), templates, items), undefined)
  assert.throws(() => recognize(promotion.frame, templates, items), /请打开/)
})

test('无星标的家具解锁弹窗在自动右侧裁切和手动整帧中均只记解锁', () => {
  for (const [name,id] of [['星空下露天影院',2175],['海岸边大音响',2529],['菇木小圆凳',1525],
    ['专业放映机',2532],['专业拍摄补光灯',2531],['海岸边爆米花车',2530]]) {
    const { frame } = banner(undefined, name)
    const scan = { kind: 'furniture', hits: [{ key: `furniture:${id}`, name, value: 1 }] }
    assert.deepEqual(recognizeUnlock(crop(frame), templates, items), scan)
    assert.deepEqual(recognize(frame, templates, items), scan)
    assert.equal(mergeScan(scan, { [`furniture:${id}`]: 1 }).changed, false)
  }
})

test('小尺寸名称少一行时按字号复核，残缺半行时拒绝录入', () => {
  const { frame, rgba } = banner(undefined, '海岸边大音响')
  rgba.fill(245, 476*2560*4, 477*2560*4)
  const scan = { kind: 'furniture', hits: [{ name: '海岸边大音响', key: 'furniture:2529', value: 1 }] }
  assert.deepEqual(recognizeUnlock(crop(frame), templates, items), scan)
  assert.deepEqual(recognize(frame, templates, items), scan)
  rgba.fill(245, 461*2560*4, 477*2560*4)
  assert.equal(recognizeUnlock(crop(frame), templates, items), undefined)
})

test('苍蓝萤石台阶的同名制作资料仅按已核实的家具别名合并，保留正式手账键', () => {
  const name='苍蓝萤石台阶', key='furniture:2221'
  const { frame }=banner(undefined,name)
  const expected={kind:'furniture',hits:[{name,key,value:1}]}
  const pair=candidates.filter(i=>i.name===name)
  assert.equal(pair.length,2)
  assert.equal(pair.find(i=>i.key==='furniture:152024').aliasOf,key)
  assert.deepEqual(inspectUnlock(crop(frame),templates,candidates),expected)
  assert.deepEqual(recognize(frame,templates,candidates),expected)
  assert.deepEqual(inspectUnlock(crop(frame),templates,pair.toReversed()),expected)
  for(const aliasOf of [undefined,'furniture:2222']) {
    const unverified=pair.map(row=>row.max?row:{...row,aliasOf})
    assert.equal(inspectUnlock(crop(frame),templates,unverified),'unresolved')
  }
  assert.equal(inspectUnlock(crop(frame),templates,[...pair,{...pair[0],key:'other:1',kind:'other'}]),'unresolved')
})

test('家具解锁弹窗拒绝同名、相近候选、分离后缀和多标题', () => {
  const { frame, rgba } = banner(undefined, '菇木小圆凳')
  const scan = (entries = items, t = templates) => recognizeUnlock(crop(frame), t, entries)
  const item = items.find(i => i.name === '菇木小圆凳')
  assert.equal(scan([...items, { ...item, key: 'furniture:duplicate' }]), undefined)
  const words = new Map(templates.words), row = words.get(5)
  words.set(5, [...row, { ...row.find(p => p.name === item.name), name: '印花小圆凳' }])
  assert.equal(scan(items, { ...templates, words }), undefined)
  const other = banner(undefined, '专业放映机')
  rgba.set(other.rgba.subarray(400*2560*4, 530*2560*4), 700*2560*4)
  assert.equal(scan(), undefined)
  assert.equal(recognize(frame, templates, items).hits[0].name, item.name)
  rgba.fill(245, 700*2560*4, 830*2560*4)
  for (let y=445;y<477;y++) rgba.copyWithin((y*2560+2260)*4, (y*2560+2050)*4, (y*2560+2085)*4)
  assert.equal(scan(), undefined)
  assert.throws(() => recognize(frame, templates, items), /请打开/)
})

test('解锁弹窗只记当前生物，缺失星标或标题时跳过', () => {
  const { frame, rgba, drawStar } = banner()
  const scan = () => recognize(frame, templates, items)
  const automatic = () => recognizeUnlock(crop(frame), templates, items)
  assert.equal(inspectUnlock(crop(frame), templates, items), 'unresolved')
  assert.equal(automatic(), undefined)
  assert.throws(scan, /请打开/)
  for (let value = 1; value <= 3; value++) {
    drawStar(value-1)
    assert.deepEqual(automatic(), scan())
    assert.deepEqual(inspectUnlock(crop(frame), templates, items), scan())
    assert.deepEqual(scan().hits, [{ key: 'creatures:41267', name: '美丽月蝶鱼', value }])
  }
  rgba.fill(245, 400*2560*4, 434*2560*4)
  assert.equal(inspectUnlock(crop(frame), templates, items), undefined)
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
