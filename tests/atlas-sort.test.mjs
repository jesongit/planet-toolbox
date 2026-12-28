import assert from 'node:assert/strict'
import test from 'node:test'
import { atlasSorts, sortAtlas } from '../src/atlas-sort.ts'
import { displayItems, search } from '../src/model.ts'
import { creatureDetails } from '../src/data/creature.ts'

const names = (rows, order) => sortAtlas(rows, order, item => item.value).map(item => item.name)

test('图鉴品质保留白色和焕彩，双向排序同级稳定、缺失置后，不重写默认顺序', () => {
  const rows = Object.freeze([
    { name: '蓝二', qualityRank: 1 }, { name: '未知' }, { name: '白', qualityRank: 0 },
    { name: '蓝一', qualityRank: 1 }, { name: '彩', qualityRank: 4 },
  ])
  assert.deepEqual(names(rows, 'quality_desc'), ['彩', '蓝二', '蓝一', '白', '未知'])
  assert.deepEqual(names(rows, 'quality_asc'), ['白', '蓝二', '蓝一', '彩', '未知'])
  assert.deepEqual(names(rows, 'default'), ['蓝二', '未知', '白', '蓝一', '彩'])
  assert.equal(displayItems.find(item => item.key === 'creatures:41001').qualityRank, 2)
  assert.equal(displayItems.find(item => item.key === 'crops:50156').qualityRank, 0)
  assert.equal(displayItems.find(item => item.key === 'flowers:50146').qualityRank, undefined)
})

test('按中文拼音和自然数字排序，菜肴体力单独排序，零体力有效', () => {
  const rows = [
    { name: '紫菜10', stamina: 0 }, { name: '紫菜2', stamina: 50 }, { name: '白菜', stamina: null },
  ]
  assert.deepEqual(names(rows, 'name_asc'), ['白菜', '紫菜2', '紫菜10'])
  assert.deepEqual(names(rows, 'name_desc'), ['紫菜10', '紫菜2', '白菜'])
  assert.deepEqual(names(rows, 'stamina_desc'), ['紫菜2', '紫菜10', '白菜'])
  assert.deepEqual(names(rows, 'stamina_asc'), ['紫菜10', '紫菜2', '白菜'])
  assert.ok(atlasSorts(rows).stamina_desc)
  assert.deepEqual(Object.keys(atlasSorts([{ kind: 'neighbors', max: 0 }])), ['default', 'name_asc', 'name_desc'])
})

test('成就按完成比例排序，不可标记条目排在零进度之后', () => {
  const rows = [
    { name: '无进度栏', max: 0 }, { name: '未开始', max: 2, value: 0 },
    { name: '已完成', max: 1, value: 1 }, { name: '部分完成', max: 3, value: 2 },
  ]
  assert.deepEqual(names(rows, 'progress_desc'), ['已完成', '部分完成', '未开始', '无进度栏'])
  assert.deepEqual(names(rows, 'progress_asc'), ['未开始', '部分完成', '已完成', '无进度栏'])
})

test('生物卡片只显示限制条件，按地区归组时保留星屿特产，全地区排最后', () => {
  const rows = ['全地区', '塔法', '禾夏', '沐雪季星屿特产', '塔法', '星屿特产'].map((region, i) => ({
    name: region + i, creature: creatureDetails({ region, method: '捕虫', habitat: '花丛' }),
  }))
  assert.equal(atlasSorts(rows).region, '按地区')
  assert.deepEqual(names(rows, 'region'), ['禾夏2', '沐雪季星屿特产3', '塔法1', '塔法4', '星屿特产5', '全地区0'])
  assert.deepEqual(rows[3].creature, { region: '沐雪季', source: '捕虫 · 花丛 · 星屿特产', limits: '' })
  assert.deepEqual(rows[5].creature, { region: '星屿特产', source: '捕虫 · 花丛', limits: '' })
  const creatures = displayItems.filter(item => item.kind === 'creatures')
  for (const { creature } of creatures) {
    assert.doesNotMatch(JSON.stringify(creature), /全地区|全年|全天|任意天气|未知/)
  }
  const carp = creatures.find(x => x.name === '草鱼').creature
  assert.equal(carp.region, undefined)
  assert.equal(carp.source, '钓鱼 · 内陆河流')
  assert.equal(carp.limits, '')
  assert.equal(creatures.find(x => x.name === '玉带蜻').creature.limits, '春季、夏季 · 白天 · 雨天')
  assert.ok(search('任意天气 全天 草鱼').some(x => x.name === '草鱼'))
  assert.ok(search('白色 白百合').some(x => x.name === '白百合' && !x.info[0].includes('品质')))
})
