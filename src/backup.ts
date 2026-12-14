import {
  JOURNAL_VERSION, SHARE_CODE_LENGTH, CODE_PATTERN, REF_PATTERN,
  encodeBackup, decodeBackup, validJournalProfile, type JournalBackup, type CreatureStar, type CookingStar,
} from '../offline/lib/journal-backup.ts'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { journalEntries, journalKey, normalizeFurnitureMarks } from './catalog-core.ts'

import { profileError, readLocalProfile, saveProfile, type Profile, type LocalProfile } from './shop-publish.ts'
import journal from '../.catalog/journal.json' with { type: 'json' }

export type Marks = Record<string, number>
export type ShareRestore = (marks: Marks, silent: true, canCommit: undefined, source: 'share-code') => Promise<boolean>

function sharedProfile({ nick, starCode, uid }: Profile): Profile {
  const profile = { nick: nick.trim(), starCode: starCode.trim(), uid: uid.trim() }
  const error = profileError(profile)
  if (error || !validJournalProfile(profile)) throw Error(error || '请核对昵称、星空码和 UID。')
  return profile
}

export function adoptProfile(profile: Profile, previous: LocalProfile | undefined) {
  const current = readLocalProfile()
  if (!current || !previous || JSON.stringify(current) !== JSON.stringify(previous)) {
    throw Error('本机个人信息已变化或无法读取，未覆盖。')
  }
  const next = sharedProfile(profile)
  const same = next.uid === current.uid
  try {
    saveProfile(same ? { ...current, ...next, reviewed: current.nick === next.nick && current.reviewed } : next)
  } catch { throw Error('个人信息保存失败，请检查本机存储。') }
  window.dispatchEvent(new Event('shop-profile'))
}

const groups = new Map([
  ['creatures', 'creatures'], ['cooking', 'cooking'], ['furniture', 'furniture'], ['appearance', 'appearance'],
  ['achievements', 'achievement-tiers'], ['crops', 'crop-variants'], ['flowers', 'flowers'], ['other', 'gathering'],
])
const sharedGroups = [...groups.values()]
const partial = ['crop-variants', 'flowers', 'gathering']
const recordable = journalEntries().filter(item => item.max > 0 && groups.has(item.kind))
  .map(item => ({ ...item, group: groups.get(item.kind)! }))
const entries = new Map(recordable.map(item => [`${item.group}:${item.id}`, item]))
const codexAliases = new Map<string, string>(Object.entries(journal.codexAliases))
export type ShareRange = { scope: string[]; mergeOnly: string[] }

export function shareCount(marks: Marks) {
  return recordable.filter(({ key }) => marks[key] > 0).length
}

export function isShareCode(code: unknown): code is string {
  return typeof code === 'string' && code.length === SHARE_CODE_LENGTH && CODE_PATTERN.test(code)
}

type ShareRequest = (command: 'create_share_code' | 'read_share_code', args: Record<string, string>) => Promise<unknown>
const request: ShareRequest = async (command, args) => {
  if (!isTauri()) throw Error('请在桌面工具箱中使用分享码')
  try { return await invoke(command, args) }
  catch (reason) { throw Error(typeof reason === 'string' ? reason : '分享码请求失败，请稍后重试') }
}

export async function exportCode(marks: Marks, send = request, profile?: Profile) {
  const backup: JournalBackup = { version: JOURNAL_VERSION, collected: {}, creatureStars: {}, cookingStars: {},
    scope: sharedGroups, mergeOnly: partial }
  if (profile) backup.profile = sharedProfile(profile)
  const normalized = normalizeFurnitureMarks(marks)
  for (const { key, id, kind, max, group } of recordable) {
    const level = normalized[key]
    if (!Number.isInteger(level) || level < 1 || level > max) continue
    const ids = backup.collected[group] ??= []
    if (kind === 'achievements') {
      for (let tier = 1; tier <= level; tier++) ids.push(`${id}-${tier}`)
    } else ids.push(id)
    if (kind === 'creatures') backup.creatureStars[id] = level as CreatureStar
    if (kind === 'cooking') backup.cookingStars[id] = level as CookingStar
  }
  if (profile && !Object.keys(backup.collected).length) {
    backup.scope = []
    backup.mergeOnly = []
  }
  const code = await send('create_share_code', { token: await encodeBackup(backup) })
  if (!isShareCode(code)) throw Error('服务返回的分享码无效，请稍后重试')
  return code
}

export async function readMarks(input: string, send = request) {
  const code = input.trim()
  if (!isShareCode(code)) throw Error('请输入六位分享码，区分大小写')
  let token = await send('read_share_code', { value: code })
  if (typeof token === 'string' && REF_PATTERN.test(token)) {
    token = await send('read_share_code', { value: token })
  }
  if (typeof token !== 'string') throw Error('未找到分享码对应的手账')
  const backup = await decodeBackup(token).catch(() => { throw Error('手账数据无效或版本不兼容，请核对分享码') })
  const incoming: Marks = {}
  const scope = (backup.scope ?? Object.keys(backup.collected)).filter(group => sharedGroups.includes(group))
  // 网站全量备份不会标注工具箱只支持部分 ID 的分组，接收端也要限制覆盖。
  const mergeOnly = new Set(scope.filter(group => partial.includes(group) || backup.mergeOnly?.includes(group)))
  let skipped = 0
  for (const [group, ids] of Object.entries(backup.collected)) {
    let matched = false
    for (const id of ids) {
      if (group === 'codex') {
        const key = codexAliases.get(id)
        if (key) {
          incoming[key] = 1
          const target = groups.get(key.split(':')[0])!
          if (!scope.includes(target)) {
            scope.push(target)
            mergeOnly.add(target)
          }
        } else skipped++
        continue
      }
      const tier = group === 'achievement-tiers' ? /^(\d+)-([1-9]\d*)$/.exec(id) : null
      const item = entries.get(journalKey(`${group}:${tier?.[1] ?? id}`))
      if (!item || (group === 'achievement-tiers' && (!tier || Number(tier[2]) > item.max))) { skipped++; continue }
      matched = true
      const level = group === 'creatures' ? backup.creatureStars[id] : group === 'cooking' ? backup.cookingStars[id] : Number(tier?.[2] ?? 1)
      incoming[item.key] = Math.max(incoming[item.key] ?? 0, level || 1)
    }
    // 数据版本不同、整组没有可识别的 ID 时，不把它误认为明确清空。
    if (ids.length && !matched && scope.includes(group)) mergeOnly.add(group)
  }
  return { incoming, skipped, scope, mergeOnly: [...mergeOnly], profile: backup.profile }
}

// Neither omission nor a lower shared star level can clear a local radiant creature.
export function importMarks(marks: Marks, incoming: Marks, range?: ShareRange) {
  const scope = new Set(range?.scope ?? Object.keys(incoming).map(key => groups.get(key.split(':')[0])))
  const next = { ...marks }
  let removed = 0, lowered = 0, matched = 0
  for (const { key, kind, group, max } of recordable) {
    if (!scope.has(group)) continue
    if (incoming[key] > 0) {
      if (!Number.isInteger(incoming[key]) || incoming[key] > max) throw Error('标记等级无效')
      matched++
    }
    if (partial.includes(group) || range?.mergeOnly.includes(group)) {
      if (incoming[key] > (marks[key] ?? 0)) next[key] = incoming[key]
      continue
    }
    if (kind === 'creatures' && marks[key] === 4) continue
    if (incoming[key] > 0) {
      if (marks[key] > incoming[key]) lowered++
      next[key] = incoming[key]
    } else if (marks[key] > 0) {
      removed++
      delete next[key]
    }
  }
  if (!matched) throw Error('没有可导入的标记')
  return { next, removed, lowered }
}

export function starChanges(marks: Marks, next: Marks) {
  let raised = 0, lowered = 0, before = 0, after = 0
  for (const { kind, key } of recordable) {
    if (kind !== 'creatures' && kind !== 'cooking') continue
    const from = marks[key] ?? 0, to = next[key] ?? 0
    // 新解锁和清除单独计数，不重复算作升降星。
    if (from && to && from < to) raised++
    if (from && to && from > to) lowered++
    if (kind === 'creatures') {
      if (from === 4) before++
      if (to === 4) after++
    }
  }
  return { raised, lowered, before, after }
}

export function mergeMarks(marks: Marks, incoming: Marks) {
  return importMarks(marks, incoming, { scope: sharedGroups, mergeOnly: sharedGroups }).next
}
