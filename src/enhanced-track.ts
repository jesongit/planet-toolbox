import type { Item } from './catalog-core.ts'
import type { QqLine } from './qq-group.ts'
import type { Profile } from './shop-publish.ts'

const zones = ['左上', '上方', '右上', '左侧', '中间', '右侧', '左下', '下方', '右下']
export type Sighting = {
  id: number; key: string; rainbow: boolean | null; star: number | null; codex: number | null; zone: string
}
export type Tracking = { enabled: boolean; interval: number; rainbow: boolean; gold: boolean; skipSelf: boolean; help: boolean }
export const trackingDefaults: Tracking = { enabled: false, interval: 5, rainbow: false, gold: true, skipSelf: false, help: false }
export const validInterval = (n: number) => Number.isInteger(n) && n >= 1 && n <= 3600

export function readTracking(raw: string | null): Tracking {
  const saved = JSON.parse(raw ?? '{}')
  // 旧图鉴字段仅用于辨认金色上线前的设置，升级时不替旧账号开通新播报。
  const legacy = !('gold' in saved) && ('rainbow' in saved || 'journal' in saved)
  return { enabled: saved.enabled === true, interval: validInterval(saved.interval) ? saved.interval : 5,
    rainbow: legacy ? saved.rainbow !== false : saved.rainbow === true,
    gold: saved.gold === undefined ? !legacy : saved.gold === true,
    skipSelf: saved.skipSelf === true, help: saved.help === true }
}

export type TrackingOwner = Pick<Profile, 'uid'> & { starCode?: string }
export type HelpOffer = { session:number; uid:string; ownerUid:string; starCode?:string; sightings:{name:string;zone:string}[] }
export type HelpReceipt = { ok:true; matched:number; notified:number }

// 只使用当前快照明确提供的房主信息，换图或缺少星空码都不补用上次的值。
export function trackingOwner(profile?: TrackingOwner): TrackingOwner | undefined {
  const uid = profile?.uid
  if (typeof uid !== 'string' || !/^\d{9}$/.test(uid) || uid === '000000000') return
  const code = profile?.starCode
  return typeof code === 'string' && /^[A-Z0-9]{8}$/.test(code) ? { uid, starCode:code } : { uid }
}

// 个体标识保留为字符串，避免长整数丢失精度。实例序号变化不应重新提醒同一个体。
function individualKey(row: Sighting) {
  const parts = /^(\d+)\/(\d+)\/\d+$/.exec(row.key)
  return parts && parts[1] === String(row.id) ? parts[1] + '/' + parts[2] : row.key
}

type Label = { rank: number; text: string }
type Target = Label & { key: string; groupText?: string }
function grouped(targets: Label[]) {
  const groups = new Map<string, { rank: number; count: number }>()
  for (const {text,rank} of targets) groups.set(text, { rank, count: (groups.get(text)?.count ?? 0) + 1 })
  return [...groups].sort((a, b) => a[1].rank - b[1].rank)
}
const more = (n: number) => '另有 ' + n + ' 个目标'
const quantity = (n: number) => n > 1 ? ' ×' + n : ''

// 常驻区始终反映当前目标，群里已通知过的个体仍可更新位置。
export function targetBanner(targets: Target[]) {
  const lines: string[] = []
  let remaining = targets.length
  for (const [text,group] of grouped(targets)) {
    const line = text + quantity(group.count)
    if (lines.length === 3 || [...lines.join('\n') + line].length > 215) break
    lines.push(line)
    remaining -= group.count
  }
  if (remaining) lines.push(more(remaining))
  return lines.join('\n')
}

export function creatureAlerts(items: Item[]) {
  const catalog = new Map(items.filter(x => x.kind === 'creatures').map(x => [Number(x.id), x]))
  const seen = new Set<string>()
  // 图鉴帮助和品质提醒分别去重。个人进度、实例标识和精确位置都留在本机。
  const offered = new Set<string>()
  function offer(rows:Sighting[], owner:TrackingOwner, player:string) {
    const batch = new Map<string, HelpOffer['sightings'][number]>()
    for (const row of rows) {
      const name = catalog.get(row.id)?.name
      if (!name || !row.key || !zones.includes(row.zone)) continue
      const key = player + ':' + owner.uid + ':' + individualKey(row)
      if (offered.has(key)) continue
      const pair = name + ':' + row.zone
      if (!batch.has(pair) && batch.size >= 256) continue
      offered.add(key)
      batch.set(pair, {name,zone:row.zone})
    }
    return [...batch.values()]
  }
  function match(rows: Sighting[], settings: Tracking) {
    if (!settings.enabled) return []
    const matches = new Map<string, Target>()
    for (const row of rows) {
      const item = catalog.get(row.id)
      if (!item?.name || !row.key || !zones.includes(row.zone)) continue
      const { star, codex } = row
      const quality = row.rainbow === true ? '焕彩' : row.rainbow === false && item.qualityRank === 3 ? '金色' : ''
      const tags = quality ? [quality] : []
      let upgrade = ''
      if (star !== null && [1,2,3].includes(star)) {
        if (codex === 0) tags.push('新图鉴')
        else if (codex !== null && [1,2].includes(codex) && star > codex) {
          tags.push('可升星')
          upgrade = ' ' + codex + '→' + star + ' 星'
        }
      }
      if (!tags.length) continue
      const key = individualKey(row)
      if (matches.has(key)) continue
      const zone = '（' + row.zone + '）'
      const text = tags.join(' / ') + ' · ' + item.name + upgrade + zone
      const rank = tags[0] === '焕彩' ? 0 : tags[0] === '金色' ? 1 : tags[0] === '新图鉴' ? 2 : 3
      // 群消息只用选中的品质、名称和区域，绝不复用含个人图鉴进度的本地文案。
      const broadcast = quality === '焕彩' ? settings.rainbow : quality === '金色' && settings.gold
      const groupText = broadcast ? quality + ' · ' + item.name + zone : undefined
      matches.set(key, {key, text, rank, groupText})
    }
    return [...matches.values()]
  }
  // 只有实际准备发群时才占用个体。跳过本岛、限流和本机显示均不消费群提醒。
  function collect(targets: Target[], profile: TrackingOwner, player = '') {
    const owner = trackingOwner(profile)
    if (!owner) return
    const fresh: Label[] = []
    for (const target of targets) {
      if (!target.groupText) continue
      const key = player + ':' + owner.uid + ':' + target.key
      if (seen.has(key)) continue
      seen.add(key)
      fresh.push({ text: target.groupText, rank: target.rank })
    }
    const count = fresh.length
    if (!count) return
    const gold = fresh.some(target => target.rank === 1)
    const header = 'UID ' + owner.uid + (owner.starCode ? ' · 星空码 ' + owner.starCode : '')
    const lines: QqLine[] = [{ text: header, style: 'quote' }]
    const icons = ['✨', '🟡']
    // 无有效星空码时，给 Bot 核对该 UID 后补充的首行后缀留出空间。
    const reserve = owner.starCode ? 0 : ' · 星空码 XXXXXXXX'.length
    let remaining = count, length = [...header].length + reserve
    for (const [label, group] of grouped(fresh)) {
      const text = icons[group.rank] + ' ' + label + quantity(group.count)
      const rest = remaining - group.count
      const next = length + Array.from(text).length
      if ((lines.length === 9 && rest) || next + (rest ? more(rest).length : 0) > 300) break
      lines.push({ text, style: 'bold' })
      length = next
      remaining = rest
    }
    if (remaining) lines.push({ text: more(remaining), style: 'text' })
    const message = { title: '生物追踪 · ' + count + ' 个目标', lines, ...(!owner.starCode && { ownerUid:owner.uid }) }
    return { message, count, gold }
  }
  return { match, collect, offer, reset: () => { seen.clear(); offered.clear() } }
}
