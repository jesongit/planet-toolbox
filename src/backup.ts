import {
  JOURNAL_VERSION, REF_PATTERN,
  encodeBackup, decodeBackup, validJournalProfile, type JournalBackup, type CreatureStar, type CookingStar,
} from '../offline/lib/journal-backup.ts'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { journalEntries, journalKey, normalizeFurnitureMarks } from './catalog-core.ts'

import { readLocalProfile, saveProfile, type Profile, type LocalProfile } from './shop-publish.ts'
import { journal } from './runtime-data.ts'

export type Marks = Record<string, number>
export type SyncRestore = (marks: Marks, silent: true, canCommit: () => boolean, source: 'uid-sync') => Promise<boolean>

export function backupProfile({ nick, starCode, uid }: Profile): Profile {
  const profile = { nick: nick.trim(), starCode: starCode.trim(), uid: uid.trim() }
  if (!validJournalProfile(profile)) throw Error('请核对 UID、昵称和星空码，后两项可留空。')
  return profile
}

export function profileUnchanged(previous: LocalProfile) {
  const current = readLocalProfile()
  return current?.uid === previous.uid && current.nick === previous.nick && current.starCode === previous.starCode
    && current.recognizedNick === previous.recognizedNick && current.reviewed === !!previous.reviewed
}

export function adoptProfile(profile: Profile, previous: LocalProfile | undefined) {
  if (!previous || !profileUnchanged(previous)) {
    throw Error('本机个人信息已变化或无法读取，未覆盖。')
  }
  const next = backupProfile(profile)
  const same = next.uid === previous.uid
  try {
    saveProfile(same ? { ...previous, ...next, reviewed: previous.nick === next.nick && previous.reviewed } : next)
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

export function validUid(uid: unknown): uid is string {
  return typeof uid === 'string' && /^\d{1,20}$/.test(uid)
}

type BackupRequest = (command: 'upload_journal_backup' | 'fetch_journal_backup', args: Record<string, string>) => Promise<unknown>
const request: BackupRequest = async (command, args) => {
  if (!isTauri()) throw Error('请在桌面工具箱中使用手账备份')
  try { return await invoke(command, args) }
  catch (reason) { throw Error(typeof reason === 'string' ? reason : '手账备份请求失败，请稍后重试') }
}

// Bot 覆盖预览与 v6 编码使用同一份有效标记。绑定 QQ 群不读取手账。
export function sharedMarks(marks: Marks) {
  const normalized = normalizeFurnitureMarks(marks)
  const result: Marks = {}
  for (const { key, max } of recordable) {
    const level = normalized[key]
    if (Number.isInteger(level) && level > 0 && level <= max) result[key] = level
  }
  return result
}

function journalBackup(marks: Marks, profile?: Profile) {
  const backup: JournalBackup = { version: JOURNAL_VERSION, collected: {}, creatureStars: {}, cookingStars: {},
    scope: sharedGroups, mergeOnly: partial, ...(profile && { profile }) }
  const normalized = sharedMarks(marks)
  for (const { key, id, kind, group } of recordable) {
    const level = normalized[key]
    if (!level) continue
    const ids = backup.collected[group] ??= []
    if (kind === 'achievements') {
      for (let tier = 1; tier <= level; tier++) ids.push(`${id}-${tier}`)
    } else ids.push(id)
    if (kind === 'creatures') backup.creatureStars[id] = level as CreatureStar
    if (kind === 'cooking') backup.cookingStars[id] = level as CookingStar
  }
  if (!Object.keys(backup.collected).length) {
    backup.scope = []
    backup.mergeOnly = []
  }
  return backup
}

// 网页导入仅传现有图鉴进度，保留浏览器内的个人资料，不写云端备份。
export async function encodeWebsiteJournal(marks: Marks) {
  const backup = journalBackup(marks)
  if (!backup.scope?.length) return
  return encodeBackup(backup)
}

export async function encodeJournal(marks: Marks, personal: Profile) {
  const profile = backupProfile(personal)
  const token = await encodeBackup(journalBackup(marks, profile))
  return { uid: profile.uid, token }
}

export async function uploadBackup(marks: Marks, personal: Profile, send = request, canUpload = () => true) {
  const { uid: expected, token } = await encodeJournal(marks, personal)
  if (!canUpload()) throw Error('本机资料已变化，请重新确认上传。')
  const uid = await send('upload_journal_backup', { token })
  if (uid !== expected) throw Error('服务返回的 UID 不一致，无法确认上传结果。')
  return expected
}

export async function readMarks(input: string, send = request) {
  const uid = typeof input === 'string' ? input.trim() : ''
  if (!validUid(uid)) throw Error('UID 限 1–20 位数字')
  let token = await send('fetch_journal_backup', { value: uid })
  if (typeof token === 'string' && REF_PATTERN.test(token)) {
    token = await send('fetch_journal_backup', { value: token })
  }
  if (typeof token !== 'string') throw Error('未找到该 UID 的手账')
  const data = await decodeMarks(token)
  if (!data.profile) throw Error('备份缺少 UID，已取消同步。')
  if (data.profile.uid !== uid) throw Error('备份 UID 不一致，已取消同步。')
  return { ...data, profile: data.profile }
}

// 旧分享档可独立解析，但没有匹配名片的内容不能用于 UID 同步。
export async function decodeMarks(token: string) {
  const backup = await decodeBackup(token).catch(() => { throw Error('手账数据无效或版本不兼容') })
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
