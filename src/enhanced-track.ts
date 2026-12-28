import type { Item } from './catalog-core.ts'
import type { QqLine } from './qq-group.ts'
import type { Profile } from './shop-publish.ts'

const zones = ['左上', '上方', '右上', '左侧', '中间', '右侧', '左下', '下方', '右下']
export type Sighting = {
  id: number; key: string; rainbow: boolean | null; star: number | null; codex: number | null; zone: string
}
export type Tracking = { enabled: boolean; interval: number; rainbow: boolean; gold: boolean; journal: boolean }
export const trackingDefaults: Tracking = { enabled: false, interval: 5, rainbow: true, gold: false, journal: true }
export const validInterval = (n: number) => Number.isInteger(n) && n >= 1 && n <= 3600

export function readTracking(raw: string | null): Tracking {
  const saved = JSON.parse(raw ?? '{}')
  return { enabled: saved.enabled === true, interval: validInterval(saved.interval) ? saved.interval : 5,
    rainbow: saved.rainbow !== false, gold: saved.gold === true, journal: saved.journal !== false }
}

export type TrackingOwner = Pick<Profile, 'uid' | 'nick'> & { starCode?: string }

// 只使用当前快照明确提供的房主信息，换图或缺少星空码都不补用上次的值。
export function trackingOwner(profile?: TrackingOwner): TrackingOwner | undefined {
  const uid = profile?.uid
  if (typeof uid !== 'string' || !/^\d{9}$/.test(uid) || uid === '000000000') return
  const raw = typeof profile?.nick === 'string' ? profile.nick : ''
  const safe = [...raw].length <= 16 && !/[\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}]/u.test(raw.replaceAll('\u200d', ''))
  const nick = safe ? raw.trim().replaceAll('@', '＠').replaceAll('<', '＜').replaceAll('>', '＞') : ''
  const code = profile?.starCode
  return typeof code === 'string' && /^[A-Z0-9]{8}$/.test(code) ? { uid, nick, starCode:code } : { uid, nick }
}

// 个体标识保留为字符串，避免长整数丢失精度。实例序号变化不应重新提醒同一个体。
function individualKey(row: Sighting) {
  const parts = /^(\d+)\/(\d+)\/\d+$/.exec(row.key)
  return parts && parts[1] === String(row.id) ? parts[1] + '/' + parts[2] : row.key
}

export function creatureAlerts(items: Item[]) {
  const catalog = new Map(items.filter(x => x.kind === 'creatures').map(x => [Number(x.id), x]))
  const seen = new Set<string>()
  function collect(rows: Sighting[], settings: Tracking, profile: TrackingOwner, onDuplicate?: () => void) {
    const owner = trackingOwner(profile)
    if (!settings.enabled || !owner) return
    const groups = new Map<string, { rank: number; count: number }>()
    let count = 0, gold = false, duplicate = false
    for (const row of rows) {
      const item = catalog.get(row.id)
      if (!item?.name || !row.key || !zones.includes(row.zone)) continue
      const { star, codex } = row
      const tags = []
      let upgrade = ''
      if (row.rainbow === true && settings.rainbow) tags.push('焕彩')
      if (row.rainbow === false && settings.gold && item.qualityRank === 3) tags.push('金色')
      if (settings.journal && star !== null && [1,2,3].includes(star)) {
        if (codex === 0) tags.push('新图鉴')
        else if (codex !== null && [1,2].includes(codex) && star > codex) {
          tags.push('可升星')
          upgrade = ' ' + codex + '→' + star + ' 星'
        }
      }
      if (!tags.length) continue
      const key = owner.uid + ':' + individualKey(row)
      if (seen.has(key)) {
        duplicate = true
        continue
      }
      // 提交前占用，等待回执或结果不明时也不重发。
      seen.add(key)
      if (tags[0] === '金色') gold = true
      count++
      const text = tags.join(' / ') + ' · ' + item.name + upgrade + '（' + row.zone + '）'
      const rank = tags[0] === '焕彩' ? 0 : tags[0] === '金色' ? 1 : tags[0] === '新图鉴' ? 2 : 3
      groups.set(text, { rank, count: (groups.get(text)?.count ?? 0) + 1 })
    }
    if (!count) {
      if (duplicate) onDuplicate?.()
      return
    }
    const header = '房主 ' + (owner.nick ? owner.nick + ' · ' : '') + 'UID ' + owner.uid +
      (owner.starCode ? ' · 星空码 ' + owner.starCode : '')
    const lines: QqLine[] = [{ text: header, style: 'quote' }]
    const icons = ['✨', '🟡', '📖', '⭐']
    const more = (n: number) => '另有 ' + n + ' 个目标'
    // 无有效星空码时，给 Bot 核对该 UID 后补充的首行后缀留出空间。
    const reserve = owner.starCode ? 0 : ' · 星空码 XXXXXXXX'.length
    let remaining = count, length = [...header].length + reserve
    for (const [label, group] of [...groups].sort((a, b) => a[1].rank - b[1].rank)) {
      const text = icons[group.rank] + ' ' + label + (group.count > 1 ? ' ×' + group.count : '')
      const rest = remaining - group.count
      const next = length + Array.from(text).length
      if ((lines.length === 9 && rest) || next + (rest ? more(rest).length : 0) > 300) break
      lines.push({ text, style: group.rank <= 1 ? 'bold' : 'text' })
      length = next
      remaining = rest
    }
    if (remaining) lines.push({ text: more(remaining), style: 'text' })
    const message = { title: '生物追踪 · ' + count + ' 个目标', lines, ...(!owner.starCode && { ownerUid:owner.uid }) }
    return { message, count, gold }
  }
  return { collect, reset: () => seen.clear() }
}
