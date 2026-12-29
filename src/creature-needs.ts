import type { Item } from './catalog-core.ts'
import type { Marks } from './backup.ts'

export type NeedRank = 2 | 3
export const needLabels = { 2:'紫色', 3:'金色' } as const
export type NeedReceipt = {
  ok:true; added:number; skipped:number; invalid:number
  confirmation:'sent' | 'failed' | 'unknown' | 'none'
}

// 群登记以全名为单位。若同名的另一条图鉴已经解锁，就不把这个名字登记成缺少。
export function missingCreatures(items: Item[], marks: Marks, rank: NeedRank) {
  const unlocked = new Set<string>(), missing = new Map<string,Item>()
  for (const item of items) {
    if (item.kind !== 'creatures' || item.max <= 0 || item.outsideCodex || !item.name) continue
    if (marks[item.key] > 0) unlocked.add(item.name)
    else if (item.qualityRank === rank && !missing.has(item.name)) missing.set(item.name,item)
  }
  return [...missing.values()].filter(item => !unlocked.has(item.name))
}

export function selectedNeedNames(cards:Item[], selected:ReadonlySet<string>) {
  return cards.filter(item => selected.has(item.name)).map(item => item.name)
}

const confirmations = {sent:'已在群内确认', failed:'登记已保存，群通知发送失败', unknown:'登记已保存，群通知结果未确认', none:''}
export function needReceipt(result: NeedReceipt, total: number) {
  if (result?.ok !== true || ![result.added,result.skipped,result.invalid].every(n => Number.isSafeInteger(n) && n >= 0)
      || total <= 0 || result.added + result.skipped + result.invalid !== total
      || typeof result.confirmation !== 'string' || !Object.hasOwn(confirmations, result.confirmation)
      || (result.added === 0) !== (result.confirmation === 'none')) throw 'unknown'
  const counts = [result.added && '新增 ' + result.added, result.skipped && '已登记 ' + result.skipped + '（未续期）',
    result.invalid && '未识别 ' + result.invalid].filter(Boolean).join(' · ')
  return [counts,confirmations[result.confirmation]].filter(Boolean).join('\n')
}

const issues = {
  unbound:'请先在「增强」绑定此 UID 的 QQ 群，无需开启增强',
  invalid_binding:'此 UID 的群绑定已失效，请重新绑定',
  tracking_refresh:'此 UID 的群绑定已失效，请重新绑定',
  pending:'请先完成此 UID 的群绑定',
  uid:'请先在「设置 → 个人」填写 9 位游戏 UID',
  not_found:'Bot 尚未开放图鉴登记接口',
  method_not_allowed:'请更新 Bot 后重新登记',
  recipient_unavailable:'请核对群开关和本人的群成员状态',
  rate_limited:'登记过于频繁，请稍后再试',
  invalid_request:'请检查 Bot 是否已更新，并核对登记名称和数量',
  busy:'群绑定正在更新，请稍后重试',
  storage:'无法读取本机群绑定，请检查存储',
  network:'无法连接 Bot，请检查网络',
  internal_error:'Bot 暂时无法登记，请稍后再试',
  timeout:'登记超时，请在群内用 /xgtj list 核对',
  request_timeout:'登记超时，请在群内用 /xgtj list 核对',
  unknown:'未确认登记结果，请在群内用 /xgtj list 核对',
} as const
export function needIssue(error: unknown) {
  const code = typeof error === 'string' && Object.hasOwn(issues, error) ? error as keyof typeof issues : 'unknown'
  return { code, message:issues[code] }
}
