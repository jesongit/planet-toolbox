import { flowerRecipeGroups, flowerRecipeNote } from '../offline/lib/flower-recipes.ts'
import { qualityName } from '../src/data/quality.ts'

const joined = (...parts) => [...new Set(parts.filter(Boolean))].join(' · ')
const line = (title, text) => text && `${title}　${text}`

function achievement(x) {
  const major = x.categoryKnown ? x.major : '其他'
  const targets = x.tiers.map(t => t.target).join('、')
  const goals = x.tracker?.goals?.join('、')
  // 原始配置只提供数值，不推定奖励货币。
  const extra = line('各档奖励值', x.tiers.map(t => t.rawRewardValue).join('、'))
  return {
    id: x.id, name: x.name, extra, targets: x.tiers.map(t => t.target),
    info: [x.desc.replace(/\s+/g, ''), line('各档目标', targets), extra,
      joined(major, x.minor || '其他'), goals !== targets && line('追踪目标', goals)],
  }
}

function cropVariant(crop, v) {
  const growth = crop.codexGrowth
  const extra = growth && `${growth.maturityDays}天成熟 · 收获 ${growth.harvestRounds} 茬`
  return {
    id: v.plantId, codexId: v.fruitId, seedId: crop.seedId, name: v.fruitName || v.plantName, icon: v.icon, en: crop.en,
    aliases: [v.fruitId, crop.seedId, v.rankCode === 'normal' && '常规'], extra,
    info: [joined(crop.seedName, v.form, v.rank), extra, line('种子来源', crop.source),
      joined(...v.mutation.split(',')), v.plantName],
  }
}

function flowerEntries(flowers, materials) {
  const names = new Map(flowers.map(f => [f.plantId, f.materialName]))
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
  return flowers.map(f => {
    const source = f.source.replaceAll('铲子挖取获得', '挖取').replaceAll('种植获得', '种植')
    const route = line('杂交参考', parents.get(f.plantId))
    const offspring = line('配对参考', children.get(f.plantId)?.join('；'))
    const extra = route || line('配对参考', children.get(f.plantId)?.[0]) || f.budName
    return {
      id: f.plantId, codexId: f.materialId, name: f.materialName, icon: materials[f.materialId]?.icon || f.icon,
      aliases: [f.materialId, f.budId, f.plantName, f.source, line('品质', qualityName(f.flowerQualityRank))], extra, qualityRank: f.flowerQualityRank,
      info: [source || (f.harvestNote && '靠近花朵按 F 采集'),
        route, offspring, (route || offspring) && flowerRecipeNote(f.materialName), f.budName],
    }
  })
}

function gatheringEntries(garden, codex) {
  const taken = new Set([...garden.crops.flatMap(c => c.variants.map(v => v.fruitId)), ...garden.flowers.map(f => f.materialId)])
  const formal = new Map(codex.filter(x => !x.homepageExclusion && (x.category === 'plants' || x.category === 'materials'))
    .map(x => [x.id, x]))
  const chains = new Map(garden.chains.map(c => [c.stages.at(-1)?.id, c.chain]))
  // 正式图鉴之外只补有来源的采集材料，略过重复的树苗、灌木和野草阶段。
  return garden.gathering.filter(x => !taken.has(x.id) && (formal.has(x.id) ||
    (x.source && !['树木', '灌木', '野草'].includes(x.category)))).map(x => {
    const major = ['树木', '灌木'].includes(x.category) ? '环境植物' :
      ['野草', '野果与蘑菇'].includes(x.category) ? '采摘材料' : '杂物'
    const qualityRank = formal.get(x.id)?.materialQualityRank
    const extra = joined(major, x.category)
    const desc = x.desc?.replace(/\n/g, '')
    const summary = x.source.length > 24 && desc && desc.length <= 24 ? desc : x.source
    return { id: x.id, name: x.name, icon: x.icon, en: x.en, aliases: [x.tag, qualityName(qualityRank)], extra, qualityRank,
      section: major !== '杂物' ? 'plants' : undefined,
      info: [summary, extra, x.source, chains.get(x.id), desc] }
  })
}

export function extraGroups(read, materials) {
  const garden = read('gardening')
  return {
    achievements: read('achievements').map(achievement),
    crops: garden.crops.flatMap(crop => crop.variants.map(v => cropVariant(crop, v))),
    flowers: flowerEntries(garden.flowers, materials),
    other: gatheringEntries(garden, read('codex')),
  }
}
