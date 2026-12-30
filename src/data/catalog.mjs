import pinyin from 'tiny-pinyin'
import { flowerRecipeGroups, flowerRecipeNote } from '../../offline/lib/flower-recipes.ts'
import { buildSpecial } from './special.mjs'
import { furnitureAliases, orderCatalog } from './catalog-order.mjs'
import { creatureDetails } from './creature.ts'
import { marketQualities, qualityName, validQualityRank } from './quality.ts'

const labels = { creatures: '动物 生物', furniture: '家具', appearance: '外观', achievements: '成就', crops: '作物', flowers: '花卉', other: '其他 采集' }
const index = rows => new Map(rows.map(x => [x.id, x]))
const unique = parts => [...new Set(parts.filter(Boolean))]
const joined = (...parts) => unique(parts).join(' · ')
const line = (title, text) => text && `${title}　${text}`

function row(kind, x, max, { name = x.name, image = x.image, en = x.en, section, targets, extra, info, aliases = [], marketRank }) {
  const words = [labels[kind], section === 'clothing' && '服饰', en, x.group, extra, ...aliases].filter(Boolean).join(' ').toLowerCase()
  const lines = unique(info)
  return { kind, id: String(x.id), key: `${kind}:${x.id}`, name, max, words, qualityRank: validQualityRank(x.qualityRank ?? marketRank),
    icon: image ? `http://planetimg.localhost/${image}` : '', info: lines.length ? lines : ['暂无来源'],
    ...(kind === 'creatures' && { creature: creatureDetails(x) }),
    ...(kind === 'crops' && { fruitId: x.fruitId, seedId: x.seedId }),
    ...(section && { section }), ...(targets && { targets }), ...(extra && { extra }) }
}

function creature(x, marketRank) {
  const extra = joined(x.method, x.season)
  const size = x.minCm != null && x.maxCm != null && `${x.minCm}–${x.maxCm} 厘米`
  return row('creatures', x, 4, { extra, marketRank, info: [joined(x.habitat, x.time, x.weather), extra,
    joined(x.category, x.region), line('尺寸', size)] })
}

function furniture(items, sets, materials, aliases) {
  return items.map(x => {
    const setName = sets.get(x.setId)?.name
    const mats = (x.materials ?? []).map(({ itemId, quantity }) => `${materials.get(itemId)?.name ?? itemId} ×${quantity}`).join('；')
    const full = mats || setName
    const parts = full?.split('；')
    const extra = full?.length > 24 && parts.length > 2 ? `${parts.slice(0, 2).join('；')} 等${parts.length}项` : full
    const summary = x.obtain?.length > 24 ? x.obtain.split('；')[0] : x.obtain
    return row('furniture', x, Number(!aliases[`furniture:${x.id}`]), { extra,
      info: [summary || joined(x.group, x.tag), full, x.obtain, x.cardSource !== x.obtain && line('创想卡', x.cardSource),
        joined(setName, x.tag, x.tag2)] })
  })
}

function appearance(items, sets) {
  return items.map(x => {
    const section = ['妆容发型', '工具皮肤'].includes(x.category) ? 'appearance' : 'clothing'
    const extra = joined(sets.get(x.setId)?.name, x.obtain)
    return row('appearance', x, 1, { section, extra,
      info: [joined(x.category, x.tag2?.split(',')[0] || x.tag?.split(',')[0]), extra, joined(x.tag, x.tag2)] })
  })
}

function achievements(items) {
  // 同一大类、小类按首次出现顺序归组，不以显示名称的字典序排序。
  const groups = new Map()
  for (const x of [...items].sort((a, b) => a.id - b.id)) {
    const major = x.categoryKnown ? x.major : '其他'
    if (!groups.has(major)) groups.set(major, new Map())
    const minors = groups.get(major)
    if (!minors.has(x.minor)) minors.set(x.minor, [])
    const targets = x.tiers.map(t => t.target)
    const rewards = x.tiers.map(t => t.rawRewardValue)
    const extra = rewards.length && rewards.every(Number.isFinite) && line('各档奖励值', rewards.join('、'))
    minors.get(x.minor).push(row('achievements', x, targets.length, { targets, extra,
      info: [x.description.replace(/\s+/g, ''), line('各档目标', targets.join('、')), extra, joined(major, x.minor || '其他')] }))
  }
  return [...groups.values()].flatMap(minors => [...minors.values()].flat())
}

function crops(variants, seeds, official, ranks) {
  return variants.map(x => {
    const seed = seeds.get(x.seedId)
    if (!seed) throw Error(`作物缺少种子 ${x.id}`)
    const extra = seed.maturityDays && seed.harvestRounds && `${seed.maturityDays}天成熟 · 收获 ${seed.harvestRounds} 茬`
    return row('crops', x, Number(official.has(`crops:${x.id}`)), { name: x.fruitName || x.name, en: seed.en, extra,
      marketRank: ranks.get(x.fruitId), aliases: [x.fruitId, seed.id, x.rankCode === 'normal' && '常规'], info: [joined(seed.name, x.form, x.rank),
        extra, line('种子来源', seed.obtain), joined(...(x.mutation ?? '').split(',')), x.name] })
  })
}

function flowers(items, materials, official, ranks) {
  const names = new Map(items.map(x => [x.id, x.materialName]))
  const parents = new Map(), children = new Map()
  for (const { recipes } of flowerRecipeGroups) {
    for (const [a, b, result] of recipes) {
      if (![a, b, result].every(id => names.has(id))) continue
      parents.set(result, `${names.get(a)} × ${names.get(b)}`)
      for (const id of new Set([a, b])) {
        if (!children.has(id)) children.set(id, [])
        children.get(id).push(`${names.get(id === a ? b : a)} → ${names.get(result)}`)
      }
    }
  }
  return items.map(x => {
    const source = x.obtain?.replaceAll('铲子挖取获得', '挖取').replaceAll('种植获得', '种植')
    const route = line('杂交参考', parents.get(x.id))
    const offspring = line('配对参考', children.get(x.id)?.join('；'))
    const extra = route || line('配对参考', children.get(x.id)?.[0]) || x.budName
    return row('flowers', x, Number(official.has(`flowers:${x.id}`)), { name: x.materialName, extra,
      marketRank: ranks.get(x.materialId), image: materials.get(x.materialId)?.image || x.image,
      aliases: [x.materialId, x.budId, x.name, x.obtain, line('品质', qualityName(x.qualityRank))],
      info: [source || (x.harvestText && '靠近花朵按 F 采集'),
        route, offspring, (route || offspring) && flowerRecipeNote(x.materialName), x.budName] })
  })
}

function gathering(files, official, ranks) {
  const taken = new Set([...files['plants/variants.json'].map(x => x.fruitId), ...files['plants/flowers.json'].map(x => x.materialId)])
  const chains = new Map(files['plants/chains.json'].map(x => [x.stages.at(-1)?.id, x.stages.map(s => s.name).join(' → ')]))
  return files['plants/gathering.json'].flatMap(x => {
    const record = official.get(`other:${x.id}`)
    if (taken.has(x.id) || (!record && (!x.obtain || ['树木', '灌木', '野草'].includes(x.category)))) return []
    const major = ['树木', '灌木'].includes(x.category) ? '环境植物' : ['野草', '野果与蘑菇'].includes(x.category) ? '采摘材料' : '杂物'
    const marketRank = ranks.get(x.id)
    const extra = joined(major, x.category)
    const desc = x.description?.replace(/\n/g, '')
    const summary = x.obtain?.length > 24 && desc && desc.length <= 24 ? desc : x.obtain
    return row('other', x, Number(!!record), { extra, marketRank, section: major !== '杂物' ? 'plants' : undefined,
      aliases: [x.tag, record?.category === 'materials' && qualityName(marketRank)], info: [summary, extra, x.obtain, chains.get(x.id), desc] })
  })
}

function membership(records) {
  const kinds = new Map([['crop-variants', 'crops'], ['plants', 'other'], ['materials', 'other']])
  const official = new Map()
  for (const x of records) {
    const key = `${kinds.get(x.category) ?? x.category}:${x.entityId}`
    if (official.has(key)) throw Error(`图鉴收录重复 ${key}`)
    official.set(key, x)
  }
  return official
}

export function buildCatalog(files) {
  const official = membership(files['collection/official.json'])
  const materials = index(files['items/materials.json'])
  const market = marketQualities(files['economy/market.json'])
  const aliasMap = furnitureAliases(files['items/furniture.json'], official)
  const { cooking, neighbors, rules, cookingBonuses } = buildSpecial(files)
  const rows = orderCatalog({
    creatures: files['creatures/species.json'].map(x => creature(x, market.creatures.get(x.id))), cooking, neighbors,
    furniture: furniture(files['items/furniture.json'], index(files['items/furniture-sets.json']), materials, aliasMap),
    appearance: appearance(files['items/appearance.json'], index(files['items/appearance-sets.json'])),
    achievements: achievements(files['activities/achievements.json']),
    crops: crops(files['plants/variants.json'], index(files['plants/crops.json']), official, market.items),
    flowers: flowers(files['plants/flowers.json'], materials, official, market.items), other: gathering(files, official, market.items),
  }, files, official)
  const ranks = new Map(rows.map((x, i) => [x.key, i]))
  const aliases = Object.fromEntries(Object.entries(aliasMap).sort((a, b) => ranks.get(a[1]) - ranks.get(b[1])))
  const limits = {}, categoryAliases = [], codexAliases = {}, recognition = []
  for (const item of rows) {
    const { kind, id, name, key, max, section, info } = item
    if (max && ['furniture', 'appearance', 'cooking'].includes(kind) && !official.has(key))
      item.outsideCodex = true
    if (!/^\d+$/.test(id) || !name || key !== `${kind}:${id}` || Object.hasOwn(limits[kind] ?? {}, id)) throw Error(`无效或重复图鉴条目 ${key}`)
    const letters = name.normalize('NFKC').replace(/[^\p{L}\p{N}]/gu, '')
    const syllables = pinyin.convertToPinyin(letters, ' ', true).toLowerCase().split(' ')
    item.initials = syllables.map(s => s[0]).join('')
    item.spelling = syllables.join('')
    ;(limits[kind] ??= {})[id] = max
    if (aliases[key] && info.every(s => ['家具与装饰', '家具与装饰 · 家具', '家具'].includes(s))) categoryAliases.push(key)
    if (max && ['crops', 'flowers', 'other'].includes(kind)) {
      const alias = official.get(key).entryId
      if (!Number.isSafeInteger(alias) || Object.hasOwn(codexAliases, alias)) throw Error(`无效拾光收藏编号 ${alias}`)
      codexAliases[alias] = key
    }
    recognition.push(section === 'plants' ? [key, name, section] : [key, name])
  }
  return { items: { rows, rules, furnitureAliases: aliases, cookingBonuses },
    journal: { limits, furnitureAliases: aliases, categoryAliases, codexAliases }, recognition }
}
