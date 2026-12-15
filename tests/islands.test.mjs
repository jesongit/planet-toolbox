import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import atlas from '../offline/islands/atlas.json' with { type: 'json' }
import { createHash } from 'node:crypto'
import { islands, zones, mappedIslands } from '../src/islands.ts'
import { search } from '../src/model.ts'

function findIslands(term, mapped) {
  const matches = new Set(search(term).filter(row => row.kind === 'islands').map(row => row.id))
  return (mapped ? mappedIslands : islands).filter(row => matches.has(String(row.id)))
}

test('星屿快照保留全部岛屿与五类资源，特产及宝箱数量可读', () => {
  assert.equal(new Set(islands.map(i => i.id)).size, 85)
  const counts = {}
  for (const { groups } of islands) {
    for (const g of groups) {
      assert.ok(g.label)
      counts[g.key] = (counts[g.key] ?? 0) + g.items.length
      if (g.key === 'abundanceChest') assert.ok(g.items.every(item => item.quantity > 0))
    }
  }
  assert.deepEqual(counts, { flowers: 90, plants: 36, creatures: 610, other: 13, abundanceChest: 42 })
  assert.ok(findIslands('秋风屿 银杏', false)[0].groups.some(g => g.items.some(item => item.specialty && item.name === '银杏树')))
})

test('按原站主题匹配树木与作物特产，覆盖覆雪、种子、变种和非特产', () => {
  const names = name => islands.find(i => i.name === name).groups.flatMap(g => g.items.filter(x => x.specialty).map(x => x.name))
  const lists = islands.map(i => i.groups.flatMap(g => g.items.filter(x => x.specialty)))
  assert.equal(lists.filter(list => list.length).length, 12)
  assert.equal(lists.flat().length, 23)
  assert.deepEqual(names('杏鲍菇夜之屿'), []) // 原站类型为特产岛1，但无资源记录。
  assert.deepEqual(findIslands('特产蓝莓', false).map(i => i.name), ['雪莓屿'])
  assert.deepEqual(names('秋风屿'), ['银杏树', '银杏树种子'])
  assert.deepEqual(names('雪莓屿'), ['蓝莓', '奇异蓝莓', '丰硕蓝莓'])
  assert.deepEqual(names('雪泉屿'), ['迎客松'])
  assert.deepEqual(names('雪涛屿'), [])
  assert.deepEqual(names('栅栏屿'), [])
  assert.ok(islands.every(i => i.groups.every(g => g.key === 'plants' || g.items.every(x => !x.specialty))))
})

test('按实体编号单列园艺关联种子，未确认掉落的种子可搜索且不计入特产产出', () => {
  assert.deepEqual(islands.flatMap(i => i.relatedSeeds.filter(s => s.specialty).map(s => [i.name, s.name])), [
    ['瓜园之屿', '甜瓜种子'], ['雪泉屿', '迎客松种子'], ['松泉屿', '迎客松种子'],
    ['果园屿', '火龙果种子'], ['林中听音之屿', '龙血树种子'], ['雪莓屿', '蓝莓种子'], ['仙人掌路之屿', '仙人掌种子'],
  ])
  for (const mode of [true, false]) {
    assert.deepEqual(findIslands('迎客松种子', mode).map(i => i.name), ['雪泉屿', '松泉屿'])
    assert.deepEqual(findIslands('ykszz', mode).map(i => i.name), ['雪泉屿', '松泉屿'])
  }
  assert.deepEqual(findIslands('龙血树种子', false).map(i => i.name), ['夜岸屿', '林中听音之屿'])
  assert.deepEqual(findIslands('龙血树种子', true).map(i => i.name), ['夜岸屿'])
  assert.deepEqual(findIslands('蓝莓种子', true).map(i => i.name), ['雪莓屿'])
  assert.equal(islands.find(i => i.name === '杏鲍菇夜之屿').relatedSeeds.length, 0)
})

test('花卉、树木及不同品阶的作物按岛去重，已列入资源或宝箱的种子不重复关联', () => {
  assert.equal(islands.flatMap(i => i.relatedSeeds).length, 100)
  for (const i of islands) {
    const actual = new Set(i.groups.flatMap(g => g.items.map(item => item.id)))
    const related = new Set(i.relatedSeeds.map(s => s.id))
    assert.equal(related.size, i.relatedSeeds.length)
    for (const s of i.relatedSeeds) {
      assert.ok(!actual.has(s.id))
      assert.match(s.detail, /未确认在本岛掉落/)
      assert.ok(s.icon)
    }
    for (const g of i.groups.filter(g => ['flowers', 'plants'].includes(g.key))) {
      for (const item of g.items.filter(item => !item.name.endsWith('种子'))) {
        const link = atlas.seedLinks[item.id]
        assert.ok(link && (actual.has(link.id) || related.has(link.id)), `${i.name} ${item.name}`)
      }
    }
  }
  assert.deepEqual(islands.find(i => i.name === '秋风屿').relatedSeeds.map(s => s.name), ['栀子花丛种子'])
})

test('资源图标复用公共目录，其余按内容哈希独立打包，同名贝壳保留缺图', () => {
  const resources = islands.flatMap(i => [...i.groups.flatMap(g => g.items), ...i.relatedSeeds])
  assert.deepEqual(resources.filter(x => !x.icon).map(x => x.id), [42015])
  assert.ok(resources.some(x => x.id === 200002 && x.icon === '/brand/coin.webp'))
  const folder = new URL('../offline/islands/resources/', import.meta.url)
  const files = new Set()
  for (const item of resources) {
    const path = atlas.icons[item.id]
    if (path === '') continue
    const shared = path.startsWith('/') || item.id === 50367
    const url = item.id === 50367 ? new URL('../offline/seed-50367.webp', import.meta.url)
      : shared ? new URL(`../offline/public${path}`, import.meta.url) : new URL(`${path}.webp`, folder)
    assert.equal(item.icon, path.startsWith('/') ? path : url.href)
    const bytes = readFileSync(url)
    assert.equal(bytes.toString('ascii', 8, 12), 'WEBP')
    if (shared) continue
    files.add(`${path}.webp`)
    assert.equal(createHash('sha256').update(bytes).digest('hex'), path)
  }
  assert.deepEqual(new Set(readdirSync(folder)), files)
})

test('星图资源哈希、星位和初遇均与星屿对应', () => {
  assert.equal(zones.length, 3)
  const images = new Set()
  for (const z of zones) {
    images.add(z.background)
    assert.equal(z.pins.filter(p => p.unlockVisits === 0).length, 8)
    assert.equal(z.pins.filter(p => p.unlockVisits === 8).length, 4)
    for (const p of z.pins) {
      images.add(p.icon)
      assert.ok(p.x > 0 && p.x < 1 && p.y > 0 && p.y < 1)
      assert.equal(islands.find(i => i.id === p.id)?.pin, p)
    }
    assert.equal(z.encounters.length, 3)
    for (const e of z.encounters) assert.equal(islands.find(i => i.id === e.id)?.encounter, e)
  }
  assert.equal(images.size, 12)
  for (const key of images) {
    const bytes = readFileSync(new URL(`../offline/islands/${key}.webp`, import.meta.url))
    assert.equal(bytes.toString('ascii', 8, 12), 'WEBP')
    assert.equal(createHash('sha256').update(bytes).digest('hex'), key)
  }
})

test('仅探索有星位且非邂逅的岛屿，图鉴仍可搜索初遇、资源及拼音', () => {
  const mapped = findIslands('', true)
  assert.equal(mapped.length, 36)
  assert.ok(mapped.every(i => i.pin && !i.encounter))
  assert.deepEqual(new Set(mapped.map(i => i.id)), new Set(zones.flatMap(z => z.pins.map(p => p.id))))
  assert.equal(findIslands('邂逅', true).length, 0)
  assert.equal(findIslands('伊佐奇', true).length, 0)
  assert.equal(findIslands('邂逅', false).length, 9)
  assert.equal(findIslands('未确认星域', false).length, 40)
  assert.equal(findIslands('未确认星域', true).length, 0)
  assert.equal(findIslands('伊佐奇', false)[0].encounter.note, '家园在禾夏时除外')
  assert.equal(findIslands('Ｈ８３ HXY', true)[0].name, '湖心屿')
  assert.equal(findIslands('qiufengyu 独角仙', true)[0].name, '秋风屿')
})
