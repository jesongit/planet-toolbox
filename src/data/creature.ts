type CreatureSource = Partial<Record<'region' | 'habitat' | 'method' | 'season' | 'time' | 'weather', string>>
const unrestricted = new Set(['全地区', '全年', '全天', '任意天气', '不限', '未知'])

function specific(text?: string) {
  const value = typeof text === 'string' ? text.trim() : ''
  return value && !unrestricted.has(value) ? value : undefined
}

// 只精简卡片文案，搜索仍使用原始图鉴的全部信息。
export function creatureDetails(x: CreatureSource) {
  const area = specific(x.region)
  const suffix = '星屿特产'
  const specialty = area && area !== suffix && area.endsWith(suffix)
  const region = specialty ? area.slice(0, -suffix.length) : area
  const habitat = specific(x.habitat)
  const method = specific(x.method)
  const source = [habitat ? method?.split('；')[0] : method, habitat, specialty && suffix].filter(Boolean).join(' · ')
  const limits = [x.season, x.time, x.weather].map(specific).filter(Boolean).join(' · ')
  return { region, source, limits }
}
