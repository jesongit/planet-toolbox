// 只消费同一份已验签快照。编号按领域解析，不能用名称补图或合并同名物品。
function index(rows, key = 'id') {
  return new Map(rows.map(row => [row[key], row]))
}

function buildMarket(files, image, goods, variants) {
  const crops = {}, shop = {}, consignments = {}
  const domains = new Map()
  for (const row of files['economy/market.json']) {
    const { entity, id } = row
    let base
    if (entity) {
      if (!domains.has(entity.domain)) domains.set(entity.domain, index(files[`${entity.domain}.json`]))
      base = domains.get(entity.domain).get(entity.id)
    }
    const name = row.name ?? base?.name
    if (!name) throw Error(`缺少寄售商品 ${id}`)
    consignments[id] = { name, icon: image(row.image ?? base?.image) }
  }
  for (const { seedId, variants: quotes } of files['economy/crop-prices.json']) {
    const fruit = quotes.map(q => variants.get(q.fruitId)).find(v =>
      v?.seedId === seedId && v.rankCode === 'normal' && v.formCode === 'normal')
    if (!fruit) throw Error(`缺少作物普通果实 ${seedId}`)
    crops[seedId] = { name: fruit.fruitName, icon: consignments[fruit.fruitId]?.icon || image(goods.get(fruit.fruitId)?.image) }
  }
  const { groups, offers } = files['economy/shops.json']
  const tabs = index(groups)
  const details = index(files['economy/shop-details.json'].offers)
  for (const { id, itemId, groupId } of offers) {
    const item = goods.get(itemId)
    if (!item?.name) throw Error(`缺少商店商品 ${itemId}`)
    if (!tabs.has(groupId) || !details.has(id)) throw Error(`缺少商店报价关联 ${id}`)
    const entry = shop[itemId] ??= { name: item.name, icon: image(item.image), price: null }
    // 备忘所需的折扣不计入常规报价，仅在备忘出现的物品仍保留名称。
    if (tabs.get(groupId).tabId === 5) continue
    const price = details.get(id).rawField10
    if (Number.isFinite(price) && (entry.price == null || price < entry.price)) entry.price = price
  }
  return { crops, shop, consignments }
}

export function buildWorld(files) {
  const images = files['assets/images.json'].files
  function image(id) {
    if (!id) return ''
    if (!/^[0-9a-f]{64}$/.test(id) || !Object.hasOwn(images, id)) throw Error(`无效的资源图片 ${id}`)
    return `http://planetimg.localhost/${id}`
  }
  const chains = files['plants/chains.json']
  const chainIds = new Set(chains.map(c => c.id))
  const cropIds = new Set(files['plants/crops.json'].map(c => c.id))
  const variants = index(files['plants/variants.json'], 'fruitId')
  const flowers = index(files['plants/flowers.json'], 'materialId')
  const furniture = files['items/furniture.json']
  const goods = index([...files['plants/gathering.json'], ...files['items/materials.json'],
    ...files['items/currencies.json'], ...files['creatures/species.json'], ...files['plants/crops.json'],
    ...chains, ...furniture, ...files['items/appearance.json'], ...files['economy/shops.json'].items])
  const market = buildMarket(files, image, goods, variants)
  const cards = index(files['items/design-card-icons.json'])
  for (const { cardId, cardName } of furniture) {
    if (cardId) goods.set(cardId, { name: cardName, image: cards.get(cardId)?.image })
  }
  const neighbors = index(files['characters/neighbors.json'])
  const maps = files['world/regions.json'].regions.map(region => ({
    name: region.name, background: image(region.background.image), source: region.background.credit,
    pins: region.islands.map(pin => ({ id: pin.islandId, x: pin.x, y: pin.y,
      icon: image(pin.image), unlockVisits: pin.unlockVisits })),
    encounters: region.encounters.map(e => ({ id: e.islandId, name: neighbors.get(e.neighborId).name, note: e.restriction ?? '' })),
  }))

  const seeds = new Map()
  for (const chain of chains) {
    // 灌木的可采集阶段可能早于生长链末尾，保留每个阶段的实体编号。
    const targets = chain.flowerMaterialId ? [chain.flowerMaterialId] : chain.stages.map(stage => stage.id)
    for (const target of targets) {
      if (target !== chain.id) seeds.set(target, { id: chain.id, name: chain.name,
        source: chain.flowerMaterialId ? '园艺花卉采集' : '园艺生长链' })
    }
  }
  for (const { fruitId, seedId } of variants.values()) {
    seeds.set(fruitId, { id: seedId, name: goods.get(seedId).name, source: '园艺作物品种' })
  }
  const icons = {}, seedLinks = {}
  function addIcon(id) {
    icons[id] = image(goods.get(id)?.image) || market.consignments[id]?.icon || ''
  }
  const species = index(files['creatures/species.json'])
  const islands = files['world/islands.json'].map(row => {
    const groups = { flowers: [], plants: [], creatures: [], other: [], abundanceChest: [] }
    for (const { itemId: id, name, field } of row.resources) {
      const item = { id, name, detail: `客户端岛屿配置 ed.obb 表 667，字段 ${field}` }
      const flower = flowers.get(id)
      const link = seeds.get(id)
      if (link) {
        seedLinks[id] = link
        addIcon(link.id)
      }
      addIcon(id)
      if (flower) groups.flowers.push({ ...item, href: `/gardening/flowers/#flower-${flower.id}` })
      else if (species.has(id)) groups.creatures.push({ ...item, href: `/creatures/${id}/` })
      else if (variants.has(id)) groups.plants.push({ ...item, href: `/gardening/crops/#fruit-${id}` })
      else if (chainIds.has(id)) groups.plants.push({ ...item, href: `/gardening/chains/#chain-${id}` })
      else if (cropIds.has(id)) groups.plants.push({ ...item, href: '/gardening/crops/' })
      else (link ? groups.plants : groups.other).push({ ...item, href: `/gathering/all/#gather-${id}` })
    }
    for (const { itemId: id, quantity } of row.abundanceChest?.items ?? []) {
      const name = goods.get(id)?.name ?? market.consignments[id]?.name
      if (!name) throw Error(`缺少丰饶宝箱物品 ${id}`)
      addIcon(id)
      const item = { id, name, detail: `丰饶宝箱奖励组 ${row.abundanceChest.groupId}（客户端表 575）`, quantity }
      if (cards.has(id)) item.href = `/design-cards/#design-card-${id}`
      else if (chainIds.has(id)) item.href = `/gardening/chains/#chain-${id}`
      groups.abundanceChest.push(item)
    }
    const priority = item => cards.has(item.id) ? 0 : item.id === 200002 ? 2 : 1
    groups.abundanceChest.sort((a, b) => priority(a) - priority(b))
    return { id: row.id, name: row.name, nameEn: row.en, region: row.region, theme: row.theme, kind: row.islandType,
      groups: Object.entries(groups).filter(([, items]) => items.length).map(([key, items]) => ({ key, items })) }
  })
  return { market, atlas: { maps, islands, icons, seedLinks } }
}
