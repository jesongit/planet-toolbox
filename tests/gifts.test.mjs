import test from 'node:test'
import assert from 'node:assert/strict'
import { items } from '../src/model.ts'
import { indexGifts } from '../src/gifts.ts'
test('友邻保留具名礼物和喜恶词条，不添加推算礼物或分值', () => {
  const friends = items.filter(i => i.friend)
  assert.equal(friends.flatMap(i => i.friend.like).length, 36)
  const find = name => friends.find(i => i.name === name).friend
  assert.deepEqual(find('云果').like.map(g => g.name), ['竹子', '苹果', '竹香苹果冰', '外婆菜饭'])
  assert.deepEqual(find('萨飞里').dislike.map(g => g.name), ['果蔬沙拉'])
  assert.deepEqual(find('萨飞里').likeTags, ['烧烤', '棕色', '藤草'])
  assert.deepEqual(find('萨飞里').dislikeTags, ['浴缸', '饮品'])
  assert.equal(find('鹤玉').like.find(g => g.name === '迎客松种子').affinity, undefined)
  assert.equal(find('绵朵莉').like.find(g => g.name === '眠月睡袍').id, 1160515)
  assert.equal(resolve({ id: 1160515, name: '眠月睡袍' }).kind, 'appearance')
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

test('服饰仍可查阅，并出现在对应友邻的偏爱列表中', () => {
  for (const [name, clothing] of [['绵朵莉', '眠月睡袍'], ['萨飞里', '骄阳橙运动鞋'], ['缇卡', '时尚黑猫眼墨镜']]) {
    const row = items.find(i => i.name === name && i.friend)
    assert.ok(row.info.join(' ').includes(clothing))
    assert.ok(row.words.includes(clothing))
    assert.ok(row.friend.like.some(g => g.name === clothing))
    const item = items.find(i => i.kind === 'appearance' && i.name === clothing)
    assert.ok(item)
  }
})
