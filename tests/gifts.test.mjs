import test from 'node:test'
import assert from 'node:assert/strict'
import { items } from '../src/model.ts'
import { groupGifts, indexGifts, recommendGifts } from '../src/gifts.ts'
import tags from '../offline/data/gift-tags.json' with { type: 'json' }

const recommend = name => recommendGifts(items.find(i => i.name === name && i.friend).friend, items, tags, resolve)

test('偏爱按已知好感优先，词条再按不同命中数降序，排除反感与重复物品', () => {
  const gifts = recommend('云果')
  assert.deepEqual(gifts.slice(0, 5).map(g => [g.name, g.affinity]), [
    ['外婆菜饭', 4], ['竹子', 3], ['苹果', 3], ['竹香苹果冰', 3], ['听丰年种植架', 4],
  ])
  assert.ok(!gifts.some(g => g.name === '收获蔬果堆'))
  assert.equal(recommend('萨飞里')[4].affinity, undefined)
  assert.ok(recommend('多杰朗').some(g => g.name === '海岸风情烤串' && g.affinity === 2))
  assert.ok(!recommend('绵朵莉').some(g => g.name === '条纹沙滩躺椅'))
  assert.deepEqual(recommend('格连'), [])
})

test('逐位核对所有候选的好感、排除项、顺序及礼物详情', () => {
  const catalog = new Map(items.map(i => [i.key, i]))
  for (const key of Object.keys(tags)) assert.ok(catalog.has(key), key)
  for (const { friend, name } of items.filter(i => i.friend)) {
    const list = recommend(name)
    assert.equal(new Set(list.map(g => g.name)).size, list.length)
    assert.deepEqual(list.slice(0, friend.like.length), [...friend.like].sort((a, b) => (b.affinity ?? 0) - (a.affinity ?? 0)))
    const excluded = new Set([...friend.like, ...friend.dislike].map(g => resolve(g).key))
    const expected = new Map()
    for (const [key, labels] of Object.entries(tags)) {
      if (excluded.has(key) || friend.dislikeTags.some(t => labels.includes(t))) continue
      const hits = new Set(labels.filter(t => friend.likeTags.includes(t)))
      const title = catalog.get(key).name
      if (hits.size >= 2) expected.set(title, Math.max(hits.size, expected.get(title) ?? 0))
    }
    const extra = list.slice(friend.like.length)
    assert.equal(extra.length, expected.size)
    for (const [i, gift] of extra.entries()) {
      assert.equal(gift.affinity, expected.get(gift.name))
      assert.ok(!i || extra[i - 1].affinity >= gift.affinity)
      const item = resolve(gift)
      assert.equal(item.name, gift.name)
      assert.deepEqual(gift.matched, friend.likeTags.filter(t => tags[item.key].includes(t)))
    }
  }
})

test('重复词条只计一次，具名反感和仅命中一项的物品不进入推荐', () => {
  const candidates = items.filter(i => i.kind === 'furniture').slice(0, 3)
  const [a, b, c] = candidates
  const friend = { like: [], dislike: [b], likeTags: ['绿色', '绿色', '竹制'], dislikeTags: [] }
  const labels = { [a.key]: ['绿色', '绿色'], [b.key]: ['绿色', '竹制'], [c.key]: ['竹制', '绿色', '绿色'] }
  assert.deepEqual(recommendGifts(friend, candidates, labels, resolve).map(g => [g.name, g.affinity]), [[c.name, 2]])
})

const resolve = indexGifts(items, 'seed.webp')
test('偏爱和反感礼物都有对应卡片，重名时匹配编号', () => {
  const gifts = items.flatMap(x => x.friend ? [...x.friend.like, ...x.friend.dislike] : [])
  assert.ok(gifts.length)
  for (const gift of gifts) {
    const card = resolve(gift)
    assert.equal(card?.name, gift.name)
    assert.ok(card.info.length)
  }
  assert.equal(resolve({ id: 30109, name: '竹子' }).key, 'other:30109')
  assert.equal(resolve({ id: 2417, name: '鹤长生书法组' }).key, 'furniture:2417')
  assert.equal(resolve({ id: 0, name: '竹子' }), undefined)
  assert.equal(resolve({ id: 2010033, name: '果蔬沙拉' }).key, 'cooking:2110033')
  assert.equal(resolve({ id: 50367, name: '迎客松种子' }).icon, 'seed.webp')
})

test('按图鉴种类先分组，保留偏爱和好感顺序，花材、种子与未匹配礼物不丢失', () => {
  const labels = { flowers: '花卉', cooking: '菜肴', appearance: '服饰', furniture: '家具' }
  for (const { name } of items.filter(i => i.friend)) {
    const list = recommend(name)
    const groups = groupGifts(list, resolve)
    const expected = ['采集物', '花卉', '菜肴', '服饰', '家具'].map(label => ({ label,
      entries: list.filter(g => (labels[resolve(g)?.kind] ?? '采集物') === label),
    })).filter(g => g.entries.length)
    assert.deepEqual(groups.map(({ label, entries }) => ({ label, entries })), expected, name)
  }
  const groups = groupGifts(recommend('云果'), resolve)
  assert.deepEqual(groups.map(g => g.label), ['采集物', '菜肴', '服饰', '家具'])
  assert.equal(groups[1].entries[0].name, '外婆菜饭')
  const full = groupGifts(recommend('绵朵莉'), resolve)
  assert.deepEqual(full.map(g => g.label), ['采集物', '花卉', '菜肴', '服饰', '家具'])
  assert.deepEqual(full[0].entries.map(g => g.name), ['杂草'])
  assert.equal(full[1].entries.length, 31)
  assert.equal(groupGifts([{ id: 0, name: '未知礼物' }], resolve)[0].label, '采集物')
})
