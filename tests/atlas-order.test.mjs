import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { orderAtlas } from '../scripts/atlas-order.mjs'
import { extraGroups } from '../scripts/extras.mjs'

const read = name => JSON.parse(readFileSync(new URL(`../offline/data/${name}.json`, import.meta.url), 'utf8'))
const extras = extraGroups(read, read('materials'))
const original = []
for (const kind of ['creatures', 'cooking', 'neighbors', 'furniture', 'appearance', ...Object.keys(extras)]) {
  const data = extras[kind] ?? read(kind)
  for (const item of data.items ?? data) {
    const id = String(item.id ?? item.npcId)
    const section = kind === 'appearance'
      ? (['妆容发型', '工具皮肤'].includes(item.category) ? 'appearance' : 'clothing') : item.section
    original.push(Object.freeze({ kind, id, key: `${kind}:${id}`, section }))
  }
}
const rows = original.slice()
const cwd = process.cwd()
orderAtlas(rows, read)
const ids = section => rows.filter(x => (x.section === 'clothing' ? 'clothing' : x.kind) === section).map(x => Number(x.id))

test('只在同类内重排，保留行对象、分栏、主键和工作目录，重复排序结果不变', () => {
  assert.equal(process.cwd(), cwd)
  assert.deepEqual(rows.map(x => x.kind), original.map(x => x.kind))
  const byKey = new Map(original.map(x => [x.key, x]))
  assert.equal(new Set(rows).size, original.length)
  for (const row of rows) assert.equal(byKey.get(row.key), row)
  const again = rows.slice()
  orderAtlas(again, read)
  assert.deepEqual(again, rows)
})

test('网站默认首屏按生物套组、菜肴成品、家具分类和积分排列，服饰与外观分栏取序', () => {
  assert.deepEqual(ids('creatures').slice(0, 5), [41002, 41003, 41006, 41007, 41008])
  assert.deepEqual(ids('cooking').slice(0, 5), [2110029, 2110036, 2110038, 2110040, 2110043])
  assert.deepEqual(ids('furniture').slice(0, 5), [2046, 2051, 2068, 2043, 2064])
  assert.deepEqual(ids('clothing').slice(0, 5), [60598, 60686, 60341, 60342, 60365])
  assert.deepEqual(ids('appearance').slice(0, 5), [60673, 61426, 61429, 60594, 60678])
})

test('作物、花卉按正式套组排，采集只保留工具箱原有子集并将补充条目放末尾', () => {
  assert.deepEqual(ids('crops').slice(0, 6), [50164, 50165, 50166, 50167, 50168, 50156])
  assert.deepEqual(ids('flowers').slice(0, 7), [50194, 50196, 50303, 56000, 56001, 56002, 52009])
  assert.deepEqual(ids('flowers').slice(-2), [50146, 50148])
  const formal = new Set(read('codex').filter(x => !x.homepageExclusion && ['plants', 'materials'].includes(x.category)).map(x => x.id))
  const other = extras.other.map(x => x.id).sort((a, b) => a - b)
  assert.deepEqual(ids('other'), [...other.filter(id => formal.has(id)), ...other.filter(id => !formal.has(id))])
})

test('有具名喜好的友邻在前，成就按 H5 大类和小类首次出现顺序归组', () => {
  const neighbors = read('neighbors').sort((a, b) => a.npcId - b.npcId)
  assert.deepEqual(ids('neighbors'), [...neighbors.filter(x => x.prefs.like.length), ...neighbors.filter(x => !x.prefs.like.length)].map(x => x.npcId))
  const achievements = ids('achievements')
  assert.deepEqual(achievements.filter(id => [208, 209, 212, 400, 600, 602, 613].includes(id)), [208, 212, 209, 600, 613, 602, 400])
})
