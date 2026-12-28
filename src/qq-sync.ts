import { backupProfile, sharedMarks, type Marks } from './backup.ts'
import { journalKey, type Item } from './catalog-core.ts'
import { label } from './enhanced-sync.ts'
import type { LocalProfile } from './shop-publish.ts'
import { compareExtras, type CollectionExtras } from './collection-extras.ts'

export type BotJournal = {
  ok: true
  revision: string
  profile: { uid: string; nickname: string; starCode: string }
  marks: Marks
  extras?: CollectionExtras
}

const kinds: Record<string, string> = {
  creatures: '生物', furniture: '家具', appearance: '外观', cooking: '菜肴',
  achievements: '成就', crops: '作物', flowers: '花卉', other: '其他',
}

// 比较方向固定为 Bot → 本机。只展示同一份 v6 快照将要覆盖的名片和各项进度。
export function botPreview(remote: BotJournal, local: LocalProfile, marks: Marks, items: Item[], source?: CollectionExtras) {
  const profile = backupProfile(local)
  const before = remote?.profile
  if (remote?.ok !== true || before?.uid !== profile.uid || typeof before.nickname !== 'string' ||
    typeof before.starCode !== 'string' || typeof remote.revision !== 'string' || !/^[a-f0-9]{64}$/.test(remote.revision) ||
    !remote.marks || typeof remote.marks !== 'object' || Array.isArray(remote.marks)) throw 'unknown'

  if (source && remote.extras === undefined) throw 'outdated_bot'
  const extras = compareExtras(remote.extras, source)
  const identity = [
    { name: '昵称', from: before.nickname, to: profile.nick },
    { name: '星空码', from: before.starCode, to: profile.starCode },
  ].filter(x => x.from !== x.to)
  const next = sharedMarks(marks)
  const catalog = new Map(items.map(x => [x.key, x]))
  let added = 0, raised = 0, lowered = 0, cleared = 0
  const changes = []
  for (const key of new Set([...Object.keys(remote.marks), ...Object.keys(next)])) {
    const kind = key.split(':')[0]
    const old = Object.hasOwn(remote.marks, key) ? remote.marks[key] : 0
    const value = next[key] ?? 0
    if (!Object.hasOwn(kinds, kind) || !/^[a-z]+:\d+$/.test(key) || !Number.isSafeInteger(old) || old < 0) throw 'unknown'
    if (old === value) continue
    if (!value) cleared++
    else if (!old) added++
    else if (value < old) lowered++
    else raised++
    // Bot 中还可能有新版资料或旧别名；即使本机没有名称，也列出将被覆盖的编号和原值。
    const item = catalog.get(journalKey(key))
    const name = kinds[kind] + ' · ' + (item?.name ?? key) + (item && item.key !== key ? '（' + key + '）' : '')
    const describe = (n: number) => !n ? '未标记' : item && n <= item.max ? label(item, n) : String(n)
    changes.push({ key, name, from: describe(old), to: describe(value), loss: old > value })
  }
  changes.sort((a, b) => Number(b.loss) - Number(a.loss))
  return { revision: remote.revision, identity, changes, added: added + extras.added, raised, lowered, cleared, extras,
    total: changes.length + identity.length + extras.count }
}
