import type { Item } from './catalog-core.ts'
import type { LocalProfile, Profile } from './shop-publish.ts'
import { profileError } from './shop-publish.ts'
import { validJournalProfile } from '../offline/lib/journal-backup.ts'
import { compareExtras, forAccount, type CollectionExtras, type GameRecord } from './collection-extras.ts'

export type GameJournal = {
  profile: Profile
  visiting?: boolean
  codex: [number, number, number][] // 编号、图鉴分类、明确读到的进度（含 0）
  styles: number[]
  achievements: [number, number, number, number, boolean][]
  recipes: [number, number, boolean][]
  extras?: CollectionExtras
}
type Marks = Record<string, number>
const kinds: Partial<Record<Item['kind'],string>> = {
  creatures:'生物', furniture:'家具', appearance:'外观', cooking:'菜肴', achievements:'成就',
  crops:'作物', flowers:'花卉', other:'其他',
}
type Excluded = { key:string; name:string; reason:string }
function byReason(entries: Excluded[]) {
  const grouped = new Map<string, string[]>()
  for (const {name,reason} of entries) {
    if (!grouped.has(reason)) grouped.set(reason, [])
    grouped.get(reason)!.push(name)
  }
  return Array.from(grouped, ([reason,names]) => ({reason,names}))
}
const groups: Record<number, string> = { 1000: 'creatures', 1001: 'furniture', 1003: 'appearance' }
const titles = { nick: '昵称', uid: 'UID', starCode: '星空码' } as const
export function label(item: Item, value: number) {
  if (!value) return '未标记'
  if (item.targets) return value + ' 档'
  if (item.max === 1) return '已标记'
  if (value === 4) return item.kind === 'creatures' ? '焕彩' : '完美'
  return value + ' 星'
}

export function syncPreview(game: GameJournal, previous: LocalProfile, marks: Marks, items: Item[],
  aliases: Record<string, string>, canonical: (key: string) => string, record?: GameRecord) {
  const visiting = game.visiting === true
  if (visiting && previous.uid !== game.profile.uid) throw 'account_mismatch'
  // 拜访时场景星空码可能属于房主或上次拜访，绝不覆盖本人设置。
  const profile = visiting
    ? { uid: game.profile.uid, nick: game.profile.nick, starCode: previous.starCode }
    : game.profile
  if (visiting ? !validJournalProfile(profile) || !profile.nick.trim() : profileError(profile))
    throw Error('无法核实个人信息，请等待游戏加载完成后重试')
  const extras = compareExtras(forAccount(record, profile.uid), game.extras)
  const identity = (Object.keys(titles) as (keyof Profile)[]).filter(k => profile[k] !== previous[k])
    .map(k => ({ name: titles[k], from: previous[k] || '未填写', to: profile[k] }))
  const rows = new Map(items.filter(x => x.max > 0 && canonical(x.key) === x.key).map(x => [x.key, x]))
  const dishes = new Map<number, string | undefined>()
  for (const x of rows.values()) if (x.kind === 'cooking' && x.productId)
    dishes.set(x.productId, dishes.has(x.productId) ? undefined : x.key)
  const values = new Map<string, number>()
  const conflict = new Set<string>()
  function accept(key: string, value: number) {
    const row = rows.get(key)
    if (!row) return
    if (!Number.isInteger(value) || value < 0 || value > row.max || (values.has(key) && values.get(key) !== value)) conflict.add(key)
    else values.set(key, value)
  }
  for (const [id, type, value] of game.codex) {
    const key = groups[type] ? groups[type] + ':' + id : type === 1004 ? dishes.get(id)
      : type >= 1005 && type <= 1009 ? aliases[id] : undefined
    if (key) accept(canonical(key), value)
  }
  for (const id of game.styles) accept('appearance:' + id, 1)
  for (const [id, step, target, progress, done] of game.achievements) {
    const key = 'achievements:' + id
    const levels = rows.get(key)?.targets
    if (levels && (done || (step > 0 && levels[step - 1] === target && progress < target)))
      accept(key, done ? levels.length : step - 1)
    else if (rows.has(key)) conflict.add(key)
  }
  // 图鉴只证明做过这道菜。没有确切熟练度档位时保留已有星级。
  const recipes = new Map<number, [number, boolean]>()
  for (const [id, points, full] of game.recipes) {
    const prior = recipes.get(id)
    if (prior && (prior[0] !== points || prior[1] !== full)) conflict.add('cooking:' + id)
    recipes.set(id, [points, full])
  }
  const next = { ...marks }
  const changes = []
  const skipped: Excluded[] = [], absent: Excluded[] = []
  const counts = { verified:0, outside:0, missing:0, unresolved:0 }
  let added = 0, raised = 0, lowered = 0, cleared = 0
  for (const [key, item] of rows) {
    const old = marks[key] ?? 0
    let value = values.get(key)
    let uncertainLevel = false
    if (item.kind === 'cooking' && value === 0 && recipes.get(Number(item.id))?.[1]) conflict.add(key)
    if (item.kind === 'cooking' && (value === 1 || value === undefined)) {
      const recipe = recipes.get(Number(item.id))
      if (recipe?.[1] && recipe[0] === 1000) value = 4
      else if ((value === 1 && old > 1 && recipe?.[0] !== 0) || (value === undefined && recipe && recipe[0] > 0))
        uncertainLevel = true
    }
    if (value === undefined || conflict.has(key) || uncertainLevel) {
      const category = kinds[item.kind] ?? item.kind
      if (!old && value === undefined && !conflict.has(key) && !uncertainLevel) {
        const outside = !!item.outsideCodex
        counts[outside ? 'outside' : 'missing']++
        absent.push({key, name:item.name, reason:category + (outside ? ' · 正式图鉴未收录' : ' · 游戏未返回')})
      } else {
        counts.unresolved++
        const why = conflict.has(key) ? '数据冲突或档位异常' : uncertainLevel ? '熟练度不明确' : '游戏未返回，保留本地标记'
        skipped.push({key, name:item.name, reason:category + ' · ' + why})
      }
      continue
    }
    counts.verified++
    if (value === old) continue
    if (!value) { delete next[key]; cleared++ }
    else {
      next[key] = value
      if (!old) added++
      else if (value < old) lowered++
      else raised++
    }
    changes.push({ key, name: item.name, from: label(item, old), to: label(item, value), loss: old > value })
  }
  changes.sort((a, b) => Number(b.loss) - Number(a.loss))
  const total = changes.length + identity.length + extras.count
  return { identity, changes, skipped, counts, skippedGroups:byReason(skipped), absentGroups:byReason(absent),
    next, previous, profile, visiting, marks, added: added + extras.added, raised, lowered, cleared, record, extras, total }
}
export type SyncPreview = ReturnType<typeof syncPreview>
