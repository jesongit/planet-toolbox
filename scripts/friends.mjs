import { giftGuideAffinity } from '../offline/lib/neighbor-gift-affinity.ts'
import { neighborGiftTags } from '../offline/lib/neighbor-gift-tags.ts'
import appearance from '../offline/data/appearance.json' with { type: 'json' }

// 当前快照中服饰的礼物编号比图鉴编号多 1100000，同时核对名称以保留同名物品。
const clothing = new Map((appearance.items ?? appearance).map(item => [1100000 + Number(item.id), item.name]))
const canGive = gift => clothing.get(gift.id) !== gift.name

export function friendInfo(x) {
  const points = giftGuideAffinity[x.npcId]
  const tags = neighborGiftTags[x.npcId]
  return {
    birthday: x.birthday ? `${x.birthday.month}月${x.birthday.day}日` : '',
    like: x.prefs.like.filter(canGive).map(({ id, name }) => {
      const affinity = points?.[id]
      return affinity == null ? { id, name } : { id, name, affinity }
    }),
    dislike: x.prefs.dislike.filter(canGive).map(({ id, name }) => ({ id, name })),
    likeTags: tags?.likeTags ?? [],
    dislikeTags: tags?.dislikeTags ?? [],
  }
}
