import type { Channel, Request, World, WorldReceipt, uploads } from './enhanced-market.ts'
import type { journalTrace } from './journal-actions.ts'

export const uploadLabels = { crops:'菜价', shop:'格连商品', consignments:'寄售上架', sold:'寄售售罄' }
const reasons = {
  confirmed:'', unknown:'未收到完整回执，请核对市场', timeout:'请求超时，请核对市场',
  invalid:'商品或报价未被接受', conflict:'已有不同报价', limited:'发布过于频繁',
  unavailable:'行情接口不可用', network:'无法连接 Bot', invalid_binding:'群绑定已失效',
  disabled:'增强辅助已关闭', account_changed:'游戏账号已变化', failed:'上传失败',
}
type Result = keyof typeof reasons
type Row = { name:string; price?:number; quantity?:number; shiny?:boolean }
type Part = { channel:Request['channel']; result:Result; rows:Row[] }
type Owner = { uid:string; nick:string; starCode?:string }
type UploadWorld = Pick<World,'playerUid'|'visiting'|'profile'>
export type UploadRecord = { at:number; visiting:boolean; owner?:Owner; parts:Part[] }
type Lookup = (section:Channel, id:string) => { name:string } | undefined
type Trace = ReturnType<typeof journalTrace>
const limit = 100
const maxChars = 128 * 1024
const clock = new Intl.DateTimeFormat('zh-CN', { timeZone:'Asia/Shanghai', hourCycle:'h23',
  month:'long', day:'numeric', hour:'2-digit', minute:'2-digit', second:'2-digit' })

export function uploadTime(at:number) { return clock.format(at) }

function validUid(uid:unknown) {
  return typeof uid === 'string' && /^\d{9}$/.test(uid) && uid !== '000000000'
}

function key(player:string) {
  if (!validUid(player)) throw Error('无效账号')
  return 'xingjian.toolbox.upload-history.v1.' + player
}

function validCode(code:unknown):code is string {
  return typeof code === 'string' && /^[A-Z0-9]{8}$/.test(code)
}

function validOwner(owner:Owner, player:string, visiting:boolean) {
  return validUid(owner?.uid) && (owner.uid !== player) === visiting
    && typeof owner.nick === 'string' && owner.nick.trim() && [...owner.nick].length <= 16
    && !/[\p{Cc}\p{Cs}\p{Zl}\p{Zp}\p{Bidi_Control}]/u.test(owner.nick)
    && (owner.starCode === undefined || validCode(owner.starCode))
}

function uploadOwner({ profile, playerUid, visiting }:UploadWorld, replies:WorldReceipt[]):Owner | undefined {
  const { uid, nick } = profile
  if (!validOwner({uid, nick}, playerUid, visiting)) return
  // 拜访时不采用本机星空码。只认本次成功回执中与房主一致的唯一值。
  const codes = new Set<string>()
  if (!visiting && validCode(profile.starCode)) codes.add(profile.starCode)
  for (const reply of replies) {
    if ('ids' in reply && reply.ownerUid === uid && validCode(reply.starCode)) codes.add(reply.starCode)
  }
  return { uid, nick:nick.trim(), starCode:codes.size === 1 ? [...codes][0] : undefined }
}

export function uploadStatus(result:Result) {
  if (result === 'confirmed') return '已确认'
  return result === 'unknown' || result === 'timeout' ? '待核对' : '失败'
}

export function uploadReason(result:Result) { return reasons[result] }

function part(request:Request, reply:WorldReceipt, lookup:Lookup):Part {
  const { channel, body } = request
  const name = (id:number) => lookup(channel === 'sold' ? 'consignments' : channel, String(id))?.name || '#' + id
  // 只从实际提交的分项摘取展示字段。商店没有报价，售罄只关联原货位的物品名。
  const rows = channel === 'shop' ? body.items.map(row => ({ name:name(row.itemId) }))
    : channel === 'crops' ? body.entries.map(row => ({ name:name(row.cropId), price:row.price }))
    : channel === 'sold' ? [{ name:name(request.soldItemId) }]
    : body.entries.map(row => ({ name:name(row.itemId), price:row.priceMin, quantity:row.quantityMin, shiny:row.shiny }))
  const result = 'ids' in reply ? 'confirmed'
    : reply.error !== 'confirmed' && Object.hasOwn(reasons, reply.error) ? reply.error as Result : 'failed'
  return { channel, result, rows }
}

function validPart(p:Part) {
  const positive = (n:unknown) => typeof n === 'number' && Number.isSafeInteger(n) && n > 0
  return typeof p?.channel === 'string' && Object.hasOwn(uploadLabels, p.channel)
    && typeof p.result === 'string' && Object.hasOwn(reasons, p.result)
    && Array.isArray(p.rows) && p.rows.length > 0 && p.rows.every(row =>
      typeof row?.name === 'string' && row.name.length > 0
      && (p.channel === 'shop' || p.channel === 'sold' ? row.price === undefined : positive(row.price))
      && (p.channel === 'consignments' ? positive(row.quantity) && typeof row.shiny === 'boolean'
        : row.quantity === undefined && row.shiny === undefined))
}

export function readUploads(player:string):UploadRecord[] {
  const raw = localStorage.getItem(key(player))
  if (raw === null) return []
  const records = JSON.parse(raw)
  if (!Array.isArray(records) || records.length > limit || !records.every(r =>
    Number.isSafeInteger(r?.at) && r.at > 0 && Number.isFinite(new Date(r.at).getTime()) && typeof r.visiting === 'boolean'
    && (r.owner === undefined || validOwner(r.owner, player, r.visiting))
    && Array.isArray(r.parts) && r.parts.length && r.parts.every(validPart))) throw Error('上传记录损坏')
  return records
}

export function recordUpload(world:UploadWorld, at:number, todo:ReturnType<typeof uploads>['todo'],
  results:WorldReceipt[], lookup:Lookup, log:Trace) {
  if (!todo.length) return true
  let records:UploadRecord[]
  try { records = readUploads(world.playerUid) }
  catch { log('enhanced_history_read_failed'); return false }
  try {
    const parts = todo.map(({request},i) => part(request, results[i] ?? {error:'unknown'}, lookup))
    if (!parts.every(validPart)) throw Error()
    // 同时限制次数和体积，整次保留，避免挤占原有防重回执和偏好的存储空间。
    const owner = uploadOwner(world, results)
    const encoded = [JSON.stringify({ at, visiting:world.visiting, owner, parts })]
    let size = encoded[0].length + 2
    if (size > maxChars) throw Error()
    for (const old of records) {
      const text = JSON.stringify(old)
      size += text.length + 1
      if (encoded.length >= limit || size > maxChars) break
      encoded.push(text)
    }
    localStorage.setItem(key(world.playerUid), '[' + encoded.join(',') + ']')
    log(!owner ? 'enhanced_history_owner_missing' : owner.starCode ? 'enhanced_history_owner_code' : 'enhanced_history_owner_uid')
    log('enhanced_history_saved')
    return true
  } catch {
    log('enhanced_history_write_failed')
    return false
  }
}
