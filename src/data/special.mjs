import { giftGuideAffinity } from '../../offline/lib/neighbor-gift-affinity.ts'
import { neighborGiftTags } from '../../offline/lib/neighbor-gift-tags.ts'
import { validQualityRank } from './quality.ts'

const tiers = { purple: '紫色', gold: '金色', green: '绿色', blue: '蓝色', red: '红色', yellow: '黄色' }
const types = { NORMAL: '常规菜谱', INNATE: '初始自带', SECRET: '隐藏/秘制' }
const line = (title, text) => text && `${title}　${text}`
const lines = parts => [...new Set(parts.filter(Boolean))]
const icon = image => image ? `http://planetimg.localhost/${image}` : ''

function shopPrices(files) {
  // 1.2 的商品详情以 offer ID 关联，字段 10 为当前肉、蛋、奶的碎钱单价。
  const details = new Map(files['economy/shop-details.json'].offers.map(x => [x.id, x]))
  const prices = new Map()
  for (const { id, itemId } of files['economy/shops.json'].offers) {
    const detail = details.get(id)
    const price = detail?.price ?? detail?.rawField10
    if (!Number.isFinite(price)) continue
    // 多个销售条件下价格不一致时不能用任意一条覆盖其他报价。
    prices.set(itemId, prices.has(itemId) && prices.get(itemId) !== price ? undefined : price)
  }
  return prices
}

function buildCooking(files, materials) {
  const prices = files['cooking/prices.json']
  const buybacks = new Map(prices.ingredients.map(x => [x.itemId, x.price]))
  const shop = shopPrices(files)
  const conditions = new Map(files['cooking/ingredients.json'].map(x => [x.condition, x.itemIds]))
  const flowers = new Set(files['plants/flowers.json'].map(x => x.materialId))
  const rules = Object.create(null)
  function choice(itemId) {
    const material = materials.get(itemId)
    if (!material?.name) throw Error(`缺少料理食材 ${itemId}`)
    const source = material.obtain || '来源待补录'
    const buyback = buybacks.get(itemId)
    const price = source === '格连商店购买' ? shop.get(itemId) : buyback
    // 未收录来源与回收价的备选食材仍可展示，已知花材不因缺价被标成候选。
    const candidate = material.candidate ?? (!material.obtain && buyback == null && !flowers.has(itemId))
    return { itemId, name: material.name, price, buyback, source, candidate }
  }
  const cooking = files['cooking/recipes.json'].map(recipe => {
    const { name, productId, appliance, obtain, stamina } = recipe
    const id = String(recipe.id)
    const type = types[recipe.type] ?? recipe.type
    const defaults = new Map(recipe.defaultSlots?.map(x => [x.slot, x.itemId]))
    const summary = []
    const slots = recipe.ingredients.map(({ itemId, condition, label, tier, quantity, slot }) => {
      const fixed = itemId != null
      const key = fixed ? `id:${itemId}` : condition
      if (!key) throw Error(`菜谱 ${id} 缺少食材条件`)
      rules[key] ??= (fixed ? [itemId] : conditions.get(key) ?? []).map(choice)
      const color = tiers[tier]
      const text = label || materials.get(itemId)?.name
      summary.push(`${color && !text.startsWith(color) ? color : ''}${text} ×${quantity}`)
      return { key, slot, qty: quantity, fixed, label: `${color ? color + ' · ' : ''}${text} ×${quantity}`,
        recommendedId: defaults.get(slot) ?? null }
    })
    const exact = recipe.exactIngredients.map(({ itemId, quantity }) => ({ ...choice(itemId), quantity }))
    const exactText = exact.map(x => `${x.name} ×${x.quantity}`).join('；')
    const options = summary.join('；')
    const detail = exactText || options || obtain
    const parts = detail?.split('；')
    const extra = detail?.length > 24 && parts.length > 2 ? `${parts.slice(0, 2).join('；')} 等${parts.length}项` : detail
    const info = lines([[appliance, type].filter(Boolean).join(' · '), detail, exactText && line('可用食材', options),
      line('食材来源', exact.map(x => `${x.name}：${x.source}`).join(' / ')), obtain !== detail && line('获取', obtain)])
    // 保留早期版本的搜索异名，不改变展示名、识别名称或手账键。
    const aliases = recipe.aliases ?? (name === '梦幻甜瓜莓梦汁' ? ['梦幻甜莓甜梦汁'] : [])
    const words = ['菜谱', recipe.en, type, extra, ...aliases, productId].filter(Boolean).join(' ').toLowerCase()
    return { kind: 'cooking', id, productId, key: `cooking:${id}`, name, icon: icon(recipe.image), slots, info, extra, stamina,
      qualityRank: validQualityRank(recipe.qualityRank), max: 4, words }
  })
  return { cooking, rules, cookingBonuses: prices.proficiencyBonuses }
}

function buildNeighbors(files, materials) {
  const gifts = new Map(materials)
  for (const path of ['items/furniture', 'creatures/species', 'plants/chains', 'plants/gathering']) {
    for (const x of files[`${path}.json`]) gifts.set(x.id, x)
  }
  for (const x of files['items/appearance.json']) gifts.set(1100000 + x.id, x)
  for (const recipe of files['cooking/recipes.json']) gifts.set(recipe.productId, recipe)
  return files['characters/neighbors.json'].map(({ id: npcId, name, avatarImage, birthday, preferences }) => {
    const id = String(npcId)
    // 三测攻略点数与国服送礼标签仅作补充，远端偏好和显式标签优先。保留远端配置的全部偏爱与反感。
    function resolve(entries, liked) {
      const result = []
      for (const entry of entries) {
        const id = entry.id ?? entry
        const name = entry.name ?? gifts.get(id)?.name
        if (!name) continue
        const affinity = liked ? entry.affinity ?? giftGuideAffinity[npcId]?.[id] : undefined
        result.push(affinity == null ? { id, name } : { id, name, affinity })
      }
      return result
    }
    const hasBirthday = Boolean(birthday?.month && birthday?.day)
    const friend = {
      birthday: hasBirthday ? `${birthday.month}月${birthday.day}日` : '',
      like: resolve(preferences.like, true), dislike: resolve(preferences.dislike, false),
      likeTags: preferences.likeTags ?? neighborGiftTags[npcId]?.likeTags ?? [],
      dislikeTags: preferences.dislikeTags ?? neighborGiftTags[npcId]?.dislikeTags ?? [],
    }
    const likes = friend.like.map(x => x.name)
    const extra = hasBirthday ? `生日　${birthday.month} 月 ${birthday.day} 日` : undefined
    const info = lines([line('喜欢', likes.slice(0, 2).join('、')) || '暂无具名喜好', extra,
      line('还喜欢', likes.slice(2).join('、')), line('不喜欢', friend.dislike.map(x => x.name).join('、'))])
    const words = [...['友邻', extra].filter(Boolean), friend.birthday, '偏爱', ...likes, ...friend.likeTags].join(' ').toLowerCase()
    return { kind: 'neighbors', friend, id, key: `neighbors:${id}`, name, icon: icon(avatarImage), info, extra, max: 0, words }
  })
}

export function buildSpecial(files) {
  const materials = new Map(files['items/materials.json'].map(x => [x.id, x]))
  return { ...buildCooking(files, materials), neighbors: buildNeighbors(files, materials) }
}
