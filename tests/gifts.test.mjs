import test from 'node:test'
import assert from 'node:assert/strict'
import { items } from '../src/model.ts'
import { indexGifts } from '../src/gifts.ts'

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
