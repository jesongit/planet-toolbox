// 仅用于本机确认和 Bot 对比，保持网站 v6 备份的分组与含义不变。
export const extraLabels = {
  'design-cards': '创想卡', titles: '称号', avatars: '头像', 'tool-skins': '工具皮肤', suites: '套装',
} as const
export type ExtraGroup = keyof typeof extraLabels
export type CollectionExtras = {
  score?: number
  outfitIds?: string[]
  groups?: Partial<Record<ExtraGroup, string[]>>
}
export type GameRecord = { uid: string; extras: CollectionExtras }

const groups = Object.keys(extraLabels) as ExtraGroup[]
const object = (data: unknown): data is Record<string, unknown> =>
  !!data && typeof data === 'object' && !Array.isArray(data)
const sorted = (values: string[]) => [...new Set(values)].sort((a, b) => Number(a) - Number(b))

function identifiers(data: unknown): string[] {
  if (!Array.isArray(data) || data.length > 4096 || data.some(s =>
    typeof s !== 'string' || !/^[1-9]\d{0,9}$/.test(s) || Number(s) > 0xffffffff)) throw Error('收藏编号无效')
  return sorted(data)
}

export function readExtras(input: unknown): CollectionExtras {
  if (!object(input) || Object.keys(input).some(k => !['score', 'groups', 'outfitIds'].includes(k)))
    throw Error('收藏记录格式无效')
  const data: CollectionExtras = {}
  if ('score' in input) {
    const n = input.score
    if (typeof n !== 'number' || !Number.isSafeInteger(n) || n < 0 || n > 0xffffffff) throw Error('万象收藏值无效')
    data.score = n
  }
  if ('outfitIds' in input) {
    data.outfitIds = identifiers(input.outfitIds)
    if (!data.outfitIds.length) throw Error('服饰图鉴范围为空')
  }
  if ('groups' in input) {
    const source = input.groups
    if (!object(source) || Object.keys(source).some(k => !Object.hasOwn(extraLabels, k)))
      throw Error('收藏分组无效')
    for (const k of groups) if (Object.hasOwn(source, k)) {
      const ids = identifiers(source[k])
      if (ids.length) (data.groups ??= {})[k] = ids
    }
  }
  return data
}

export function readGameRecord(value: unknown): GameRecord {
  if (!object(value) || typeof value.uid !== 'string' || !/^\d{1,20}$/.test(value.uid)) throw Error('收藏账号无效')
  return { uid: value.uid, extras: readExtras(value.extras) }
}

export function forAccount(record: GameRecord | undefined, uid: string) {
  return record?.uid === uid ? record.extras : undefined
}

export function compareExtras(before: CollectionExtras = {}, source: CollectionExtras = {}) {
  const incoming = readExtras(source)
  const next = readExtras(before)
  const changes: { group: ExtraGroup; from: number; to: number; added: string[] }[] = []
  const previousScore = next.score
  const scoreChanged = incoming.score !== undefined && incoming.score !== previousScore
  if (incoming.score !== undefined) next.score = incoming.score
  // 服饰范围包含未解锁的图鉴条目。即便总数没变，换了编号也要更新统计范围。
  const oldIds = new Set(next.outfitIds)
  const newIds = new Set(incoming.outfitIds)
  const outfitChanged = !!incoming.outfitIds && (oldIds.size !== newIds.size || [...newIds].some(id => !oldIds.has(id)))
  if (incoming.outfitIds) next.outfitIds = incoming.outfitIds
  let added = 0, verified = 0
  const missing: string[] = []
  for (const group of groups) {
    const ids = incoming.groups?.[group]
    if (!ids) {
      missing.push(extraLabels[group])
      continue
    }
    verified += ids.length
    const prior = new Set(next.groups?.[group])
    const diff = ids.filter(id => !prior.has(id))
    if (!diff.length) continue
    const merged = identifiers([...prior, ...diff])
    const target = next.groups ??= {}
    target[group] = merged
    changes.push({ group, from: prior.size, to: merged.length, added: diff })
    added += diff.length
  }
  return { next, changes, previousScore, score: incoming.score, scoreChanged, outfitChanged,
    previousSize: oldIds.size, outfitSize: newIds.size, added, verified, missing,
    count: added + Number(scoreChanged) + Number(outfitChanged) }
}
export type ExtraComparison = ReturnType<typeof compareExtras>
