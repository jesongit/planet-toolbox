import pinyin from 'tiny-pinyin'
import atlas from '../offline/islands/atlas.json' with { type: 'json' }

const labels: Record<string, string> = {
  flowers: '星海花', plants: '树木与作物', creatures: '生物', other: '其他资源', abundanceChest: '丰饶宝箱',
}
export const zones = atlas.maps
export const unknownZone = '未确认星域'

// 图鉴和市场已打包的图标直接复用，额外素材交给 Vite 按内容哈希引用。
const icons = new Map(Object.entries(atlas.icons).map(([id, path]) => [Number(id),
  path === 'seed-50367' ? new URL('../offline/seed-50367.webp', import.meta.url).href
    : !path || path.startsWith('/') ? path : new URL(`../offline/islands/resources/${path}.webp`, import.meta.url).href,
]))
const seedLinks = new Map(Object.entries(atlas.seedLinks).map(([id, link]) => [Number(id), link]))

// 对应原站 IslandResourceTags。星屿类型、星位图标和生物地区均不参与特产判定。
function isSpecialty(group: string, theme: string, name: string) {
  const crop = theme.replace(/^覆雪\./, '')
  return group === 'plants' && !!crop && name.includes(crop)
}

function keywords(value: string) {
  const syllables = pinyin.convertToPinyin(value, ' ', true).split(' ')
  return [value, syllables.join(''), syllables.map(s => s[0]).join('')].join('|').toLowerCase()
}

export const islands = atlas.islands.map(island => {
  const zone = zones.find(z => z.pins.some(p => p.id === island.id) || z.encounters.some(e => e.id === island.id))
  const pin = zone?.pins.find(p => p.id === island.id)
  const encounter = zone?.encounters.find(e => e.id === island.id)
  const region = island.region === 'NPC' ? '友邻相关' : island.region
  const groups = island.groups.map(group => ({
    key: group.key, label: labels[group.key],
    items: group.items.map(item => ({
      ...item, icon: icons.get(item.id) ?? '', specialty: isSpecialty(group.key, island.theme, item.name),
      quantity: 'quantity' in item ? item.quantity : undefined,
    })),
  }))
  // 客户端园艺关系只能说明该种子能种出什么。已在本岛或宝箱列出的种子不重复展示。
  const items = groups.flatMap(g => g.items)
  const seen = new Set(items.map(item => item.id))
  const relatedSeeds = items.flatMap(item => {
    const link = seedLinks.get(item.id)
    if (!link || seen.has(link.id)) return []
    seen.add(link.id)
    return [{ id: link.id, name: link.name, icon: icons.get(link.id) ?? '', specialty: item.specialty,
      detail: `${link.source} · ${link.name} → ${item.name}，未确认在本岛掉落` }]
  }).sort((a, b) => Number(b.specialty) - Number(a.specialty))
  const area = zone?.name ?? unknownZone
  const words = [island.name, island.nameEn, region, area, island.kind, island.theme, encounter?.name ?? '',
    ...groups.flatMap(g => [g.label, ...g.items.map(item => item.name)]),
    ...items.filter(item => item.specialty).map(item => `特产${item.name}`),
    ...relatedSeeds.map(seed => `关联种子${seed.name}`)]
    .filter(Boolean).map(keywords).join('|')
  return { ...island, region, area, pin, encounter, groups, relatedSeeds, words }
})

export function findIslands(query: string, explore: boolean) {
  const terms = query.normalize('NFKC').trim().toLowerCase().split(/\s+/)
  return islands.filter(i => (!explore || (i.pin && !i.encounter)) && terms.every(term => i.words.includes(term)))
}
