import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { giftGuideAffinity } from '../offline/lib/neighbor-gift-affinity.ts'
import { neighborGiftTags } from '../offline/lib/neighbor-gift-tags.ts'
import { friendInfo } from '../scripts/friends.mjs'

const read = name => JSON.parse(readFileSync(new URL(`../offline/data/${name}.json`, import.meta.url), 'utf8'))
const neighbors = read('neighbors')
const clothing = new Set(['眠月睡袍', '骄阳橙运动鞋', '时尚黑猫眼墨镜'])

test('逐位核对网站生日、礼物及词条，只给攻略标注过的偏爱礼物展示好感', () => {
  for (const x of neighbors.items ?? neighbors) {
    const friend = friendInfo(x)
    assert.equal(friend.birthday, x.birthday ? `${x.birthday.month}月${x.birthday.day}日` : '')
    for (const key of ['like', 'dislike']) {
      assert.deepEqual(friend[key].map(({ id, name }) => ({ id, name })), x.prefs[key].filter(g => !clothing.has(g.name)).map(({ id, name }) => ({ id, name })))
      assert.deepEqual(friend[`${key}Tags`], neighborGiftTags[x.npcId]?.[`${key}Tags`] ?? [])
      for (const gift of friend[key]) {
        assert.equal(gift.affinity, key === 'like' ? giftGuideAffinity[x.npcId]?.[gift.id] : undefined)
      }
    }
  }
})

test('同一礼物按友邻分别匹配，缺失生日或词条时不补值', () => {
  const byId = id => friendInfo((neighbors.items ?? neighbors).find(x => x.npcId === id))
  assert.equal(byId(12).like.find(g => g.name === '杂草').affinity, 3)
  assert.deepEqual(byId(1018).dislike.find(g => g.name === '杂草'), { id: 50000, name: '杂草' })
  assert.deepEqual(byId(1014), {
    birthday: '', like: [], dislike: [], likeTags: [], dislikeTags: [],
  })
})
