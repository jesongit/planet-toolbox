import {
  JOURNAL_VERSION, SHARE_CODE_LENGTH, CODE_PATTERN, REF_PATTERN,
  encodeBackup, decodeBackup, type JournalBackup, type CreatureStar, type CookingStar,
} from '../offline/lib/journal-backup.ts'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { journalEntries, journalKey, normalizeFurnitureMarks } from './catalog-core.ts'

export type Marks = Record<string, number>
// Only the four collections supported by both the toolbox and the v5 website.
const sharedKinds = new Set(['creatures', 'cooking', 'furniture', 'appearance'])
const recordable = journalEntries().filter(item => item.max > 0 && sharedKinds.has(item.kind))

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

export async function exportCode(marks: Marks, send = request) {
  const backup: JournalBackup = { version: JOURNAL_VERSION, collected: {}, creatureStars: {}, cookingStars: {} }
  const normalized = normalizeFurnitureMarks(marks)
  for (const { key, id, kind, max } of recordable) {
    // A creature level of 4 would make the entire v5 backup unreadable on the website.
    const level = kind === 'creatures' && normalized[key] === 4 ? 3 : normalized[key]
    if (!Number.isInteger(level) || level < 1 || level > max) continue
    ;(backup.collected[kind] ??= []).push(id)
    if (kind === 'creatures') backup.creatureStars[id] = level as CreatureStar
    if (kind === 'cooking') backup.cookingStars[id] = level as CookingStar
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
  const keys = new Set(Object.entries(backup.collected).flatMap(([kind, ids]) => ids.map(id => journalKey(`${kind}:${id}`))))
  for (const { key, kind, id } of recordable) {
    if (!keys.has(key)) continue
    incoming[key] = (kind === 'creatures' ? backup.creatureStars[id] : kind === 'cooking' ? backup.cookingStars[id] : 1) || 1
  }
  return { incoming, skipped: keys.size - Object.keys(incoming).length }
}

function checkSharedLevels(incoming: Marks) {
  for (const [key, level] of Object.entries(incoming)) {
    if (key.startsWith('creatures:') && level > 3) throw Error('分享码不支持生物焕彩')
  }
}

// Neither omission nor a lower shared star level can clear a local radiant creature.
export function importMarks(marks: Marks, incoming: Marks) {
  checkSharedLevels(incoming)
  const next = { ...marks }
  let removed = 0, lowered = 0, matched = 0
  for (const { key, kind } of recordable) {
    if (incoming[key] > 0) matched++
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

export function mergeMarks(marks: Marks, incoming: Marks) {
  checkSharedLevels(incoming)
  const merged = { ...marks }
  for (const [key, value] of Object.entries(incoming)) merged[key] = Math.max(merged[key] ?? 0, value)
  return merged
}
