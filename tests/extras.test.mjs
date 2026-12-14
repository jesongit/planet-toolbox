import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { items, search, displayKey, journalKey, normalizeFurnitureMarks } from '../src/model.ts'
import { flowerRecipeGroups } from '../offline/lib/flower-recipes.ts'

const data = name => JSON.parse(readFileSync(new URL(`../offline/data/${name}.json`, import.meta.url), 'utf8'))
const garden = data('gardening')
const byKey = new Map(items.map(x => [x.key, x]))
const ofKind = kind => items.filter(x => x.kind === kind)

test('原有五类保留名称和主键，生物允许保存焕彩，服饰与外观只按 section 分栏', () => {
  assert.equal(byKey.size, items.length)
  for (const [kind, max] of Object.entries({ creatures: 4, cooking: 4, neighbors: 0, furniture: 1, appearance: 1 })) {
    const raw = data(kind)
    const originals = raw.items ?? raw
    assert.equal(ofKind(kind).length, originals.length)
    for (const x of originals) {
      const row = byKey.get(`${kind}:${x.id ?? x.npcId}`)
      assert.equal(row.name, x.name)
      assert.equal(row.max, journalKey(row.key) === row.key ? max : 0)
      if (kind === 'appearance') {
        assert.equal(row.section, ['服装', '鞋袜', '头饰帽饰', '饰品手持'].includes(x.category) ? 'clothing' : 'appearance')
      }
    }
  }
  assert.match(byKey.get('creatures:41001').extra, /钓鱼/)
  assert.ok(search('服饰 打底短裤').some(x => x.section === 'clothing'))
})

test('同名家具只允许标记正式图鉴项，历史勾选合并到正式编号', () => {
  const groups = [...Map.groupBy(ofKind('furniture'), x => x.name).values()].filter(group => group.length > 1)
  assert.equal(groups.length, 10)
  for (const group of groups) {
    assert.equal(group.filter(row => row.max).length, 1)
    const primary = group.find(row => row.max)
    assert.ok(group.every(row => journalKey(row.key) === primary.key))
  }
  assert.equal(displayKey('furniture:10241'), 'furniture:1101')
  assert.equal(displayKey('furniture:152027'), 'furniture:152027')
  assert.deepEqual(normalizeFurnitureMarks({ 'furniture:152027': 1, 'cooking:1': 3 }), { 'furniture:2284': 1, 'cooking:1': 3 })
})

test('正式植物沿用原植株键，额外园艺变体不可标记，同名材料单独记录', () => {
  const codex = data('codex')
  const plants = codex.filter(x => x.category === 'plants' && !x.homepageExclusion)
  const misc = new Set(codex.filter(x => x.category === 'materials').map(x => `other:${x.id}`))
  const keys = new Map(garden.crops.flatMap(crop => crop.variants.map(v => [v.fruitId, `crops:${v.plantId}`])))
  for (const f of garden.flowers) keys.set(f.materialId, `flowers:${f.plantId}`)
  const expected = new Set(plants.map(({ id, name }) => {
    const key = keys.get(id) ?? `other:${id}`
    assert.equal(byKey.get(key)?.name, name, key)
    return key
  }))
  assert.equal(expected.size, 202)
  for (const [kind, count] of Object.entries({ crops: 85, flowers: 93, other: 24 })) {
    assert.equal(ofKind(kind).filter(x => expected.has(x.key)).length, count)
    for (const x of ofKind(kind)) {
      assert.equal(x.max, Number(expected.has(x.key) || misc.has(x.key)), x.key)
      assert.ok(x.info[0] && !x.info[0].includes('\n'))
    }
  }
  assert.ok(expected.has('other:50270') && misc.has('other:30109'))
})

test('成就可按档标记，保留各档目标和奖励原值，可用拼音及分类查找', () => {
  const achievements = data('achievements')
  assert.equal(ofKind('achievements').length, achievements.length)
  for (const a of achievements) {
    const row = byKey.get(`achievements:${a.id}`)
    assert.equal(row.name, a.name)
    assert.equal(row.max, a.tiers.length)
    assert.deepEqual(row.targets, a.tiers.map(t => t.target))
    assert.ok(row.info.some(s => s.includes(a.tiers.map(t => t.target).join('、'))))
    assert.ok(row.extra.includes(a.tiers.map(t => t.rawRewardValue).join('、')))
  }
  assert.equal(search('yekafeifangke')[0].name, '「野咖啡」访客')
  assert.ok(search('鱼的足迹 dydds').some(x => x.name === '钓鱼的大师'))
})

test('作物包括所有果王变体，按图鉴周期显示成熟和收获茬数', () => {
  assert.equal(ofKind('crops').length, garden.crops.flatMap(c => c.variants).length)
  for (const crop of garden.crops) {
    for (const v of crop.variants) {
      const row = byKey.get(`crops:${v.plantId}`)
      assert.equal(row.name, v.fruitName)
      assert.ok(row.extra.includes(`${crop.codexGrowth.maturityDays}天成熟`))
      assert.ok(row.extra.includes(`${crop.codexGrowth.harvestRounds} 茬`))
    }
  }
  assert.ok(search('121057 小麦种子 变异青').some(x => x.name === '湖青果王小麦'))
})

test('花卉使用 Web 杂交路线，花材和花苞编号能反查花株', () => {
  assert.equal(ofKind('flowers').length, garden.flowers.length)
  const flower = id => byKey.get(`flowers:${id}`)
  for (const { recipes } of flowerRecipeGroups) {
    for (const [a, b, result] of recipes) {
      assert.ok(flower(result).extra.includes(`${flower(a).name} × ${flower(b).name}`))
      assert.ok(flower(a).info.some(text => text.includes(flower(result).name)))
    }
  }
  assert.ok(search('56201 56401 zxbh').some(x => x.name === '紫霞百合'))
})

test('其他只收录有来源的采集物，排除作物、花材和同类重复项', () => {
  const other = ofKind('other')
  const excluded = new Set([...garden.crops.flatMap(c => c.variants.map(v => v.fruitId)), ...garden.flowers.map(f => f.materialId)])
  assert.equal(new Set(other.map(x => `${x.extra}/${x.name}`)).size, other.length)
  for (const row of other) {
    assert.ok(!excluded.has(Number(row.id)))
    const x = garden.gathering.find(g => g.id === Number(row.id))
    assert.ok(x.source && row.info.includes(x.source))
  }
  assert.ok(search('铁矿石 敲矿').some(x => x.kind === 'other'))
})

test('市场目录复用离线图标且所有非空路径可访问', () => {
  const directory = JSON.parse(readFileSync(new URL('../.catalog/market.json', import.meta.url), 'utf8'))
  const icons = new Set(items.map(x => x.icon).filter(Boolean))
  assert.ok(Object.values(directory.shop).some(x => icons.has(x.icon)))
  for (const group of Object.values(directory)) {
    for (const { icon } of Object.values(group)) {
      if (icon) assert.ok(existsSync(new URL(`../.catalog/public${icon}`, import.meta.url)), icon)
    }
  }
})
