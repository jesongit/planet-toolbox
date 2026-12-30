import type { ShopListingScan } from './shop-listing.ts'
import { isCommonShopItem } from './shop-filter.ts'

export type Profile = { nick: string; starCode: string; uid: string }
const key = 'xingjian.toolbox.shop.profile'
export type LocalProfile = Profile & { recognizedNick?: string; reviewed?: boolean }
export function saveProfile(profile: LocalProfile) { localStorage.setItem(key, JSON.stringify(profile)) }
export function readLocalProfile(): LocalProfile | undefined {
  try {
    const data = JSON.parse(localStorage.getItem(key) ?? '{}')
    if (!data || typeof data !== 'object' || Array.isArray(data)) return
    const { nick = '', starCode = '', uid = '', recognizedNick, reviewed } = data
    if ([nick, starCode, uid].every(x => typeof x === 'string')) {
      return { nick, starCode, uid, recognizedNick: typeof recognizedNick === 'string' ? recognizedNick : undefined, reviewed: reviewed === true }
    }
  } catch { /* Keep the original value on disk. */ }
}
// Keep OCR and review details local, even when publishing before review.
export function readProfile(): Profile | undefined {
  const local = readLocalProfile()
  if (local) return { nick: local.nick, starCode: local.starCode, uid: local.uid }
}
export function editProfileField(profile: LocalProfile, field: keyof Profile, text: string): LocalProfile {
  const value = text.trim()
  if (field === 'uid' && profile.uid && profile.uid !== value) return { uid: value, nick: '', starCode: '' }
  if (field === 'nick') return { ...profile, nick: value, reviewed: false }
  return { ...profile, [field]: value }
}
export function profileError({ nick, starCode, uid }: Profile) {
  if (!uid || !nick) return '请在设置页补全昵称和 UID，或在手机首页按 Alt+W'
  if (!starCode) return '请在设置页填写星空码，或选中「我的星空码」按 Alt+W'
  if ([...nick].length > 16) return '昵称最多 16 个字'
  if (starCode && !/^[A-Za-z0-9_-]{1,32}$/.test(starCode)) return '星空码限 1–32 位字母、数字、- 或 _'
  if (uid && !/^\d{1,20}$/.test(uid)) return 'UID 限 1–20 位数字'
  return ''
}
export type Identity = { uid: string; nick: string; failure?: string } | { uid: string; starCode: string } | { error: string }
export function recordIdentity(scan: Identity, expectedUid?: string) {
  if ('error' in scan) return scan.error
  const previous = readLocalProfile()
  if (!previous) return '发布资料读取失败，已保留原记录'
  if (!/^\d{1,20}$/.test(scan.uid)) return 'UID 无法确认，未录入'
  if (expectedUid !== undefined && previous.uid !== expectedUid) return '识别期间 UID 已修改，未录入'
  const same = previous.uid === scan.uid
  if ('starCode' in scan && previous.uid && !same) return '当前 UID 不同，请先在手机首页按 Alt+W 录入'
  const next: LocalProfile = same ? previous : { nick: '', starCode: '', uid: scan.uid }
  let message: string
  if ('nick' in scan) {
    const nick = scan.nick.trim()
    if (!nick || [...nick].length > 16) {
      const failure = scan.failure || '昵称无法确认，请在设置中手填'
      if (same) return `${failure}\nUID ${next.uid}，原资料未变`
      // The phone screen already confirmed the new UID in two places.
      message = `${failure}\n仅录入 UID ${next.uid}`
    } else {
      if (nick !== next.recognizedNick) next.reviewed = false
      next.recognizedNick = nick
      next.nick ||= nick
      const kept = next.nick !== nick ? `\n保留发布昵称「${next.nick}」` : ''
      message = `识别昵称「${nick}」  UID ${next.uid}${kept}\n可在「设置 → 个人」核对或纠正`
    }
  } else {
    if (!/^[A-Z0-9]{8}$/.test(scan.starCode)) return '星空码无法确认，未录入'
    next.starCode = scan.starCode
    message = `已录入星空码 ${next.starCode}`
  }
  try { saveProfile(next) }
  catch { return '发布资料保存失败，未录入' }
  window.dispatchEvent(new Event('shop-profile'))
  return message
}
export async function publishListing(scan: ShopListingScan, profile: Profile | undefined,
  submit: (profile: Profile, ids: number[], names: string) => Promise<void>,
  select: (items: ShopListingScan['items']) => ShopListingScan['items'] | undefined = items => items) {
  if (scan.tab === '备忘所需') return '备忘所需页面的商品无法上架'
  if (!['杂货小物', '缤纷园艺', '星球建设', '服饰家居'].includes(scan.tab) || !scan.items.length) return '当前页未识别到可上架商品'
  const selected = select(scan.items.filter(item => !isCommonShopItem(item.itemId)))
  if (!selected) return ''
  if (!selected.length) return '仅识别到常驻商品，已跳过上架'
  if (!profile) return '无法上架\n发布资料读取失败'
  const error = profileError(profile)
  if (error) return `无法上架\n${error}`
  const items = new Map<number, { name: string; slots: number }>()
  let total = 0
  for (const { itemId, name, slots = 1 } of selected) {
    total += slots
    items.set(itemId, { name, slots: (items.get(itemId)?.slots ?? 0) + slots })
  }
  const lines: string[] = []
  let row = ''
  for (const { name, slots } of items.values()) {
    const label = slots > 1 ? `${name}（${slots}格）` : name
    if (row && [...row, ...label].length + 1 > 20) {
      lines.push(row)
      row = ''
    }
    row += (row ? '、' : '') + label
  }
  const names = [...lines, row].join('\n')
  try {
    await submit(profile, [...items.keys()], names)
    const heading = `已上架 ${items.size} 种商品`
    return (total > items.size ? `${heading}（${total} 格去重后）` : heading) + '\n' + names
  } catch (e) {
    return `上架未确认\n${typeof e === 'string' ? e : '请在市场核对后再试'}`
  }
}
