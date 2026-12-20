import { giftGuideAffinity } from '../offline/lib/neighbor-gift-affinity.ts'
import { neighborGiftTags } from '../offline/lib/neighbor-gift-tags.ts'

export function friendInfo(x) {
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
