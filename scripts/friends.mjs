import { giftGuideAffinity } from '../offline/lib/neighbor-gift-affinity.ts'
import { neighborGiftTags } from '../offline/lib/neighbor-gift-tags.ts'

// 网站的词条和点数来自独立的 TS 表，原始条目已包含生日和具名礼物，无需再读 JSON。
export function friendInfo(x, read) {
  const points = giftGuideAffinity[x.npcId]
  const tags = neighborGiftTags[x.npcId]
  return {
    birthday: x.birthday ? `${x.birthday.month}月${x.birthday.day}日` : '',
    like: x.prefs.like.map(({ id, name }) => {
      const affinity = points?.[id]
      return affinity == null ? { id, name } : { id, name, affinity }
    }),
    dislike: x.prefs.dislike.map(({ id, name }) => ({ id, name })),
    likeTags: tags?.likeTags ?? [],
    dislikeTags: tags?.dislikeTags ?? [],
  }
}
