// 只记录用户在本机主动确认过的开关。运行中的会话和授权每次都要重新取得。
const prefix = 'xingjian.toolbox.enhanced.master.v1.'
const validUid = (uid: string) => /^\d{9}$/.test(uid) && uid !== '000000000'

export function masterEnabled(uid: string) {
  if (!validUid(uid)) return false
  const saved = localStorage.getItem(prefix + uid)
  if (saved === null) return false
  if (saved !== '1') throw 'storage'
  return true
}

export type MasterAction = 'enable' | 'disable' | 'restore'

export async function switchMaster(action: MasterAction, uid: string, current: () => boolean,
  apply: (enabled: boolean) => Promise<number>) {
  const enabled = action !== 'disable'
  const key = prefix + uid
  if (enabled && (!validUid(uid) || !current())) throw 'invalid_binding'
  let saved = true
  // 主动关闭先清除重启偏好。即便本机存储不可写，也必须执行停用。
  if (!enabled) {
    try { localStorage.removeItem(key) } catch { saved = false }
  }
  const id = await apply(enabled)
  if (!enabled) return { id:0, saved }
  if (!Number.isSafeInteger(id) || id <= 0 || !current()) {
    await apply(false)
    throw 'disabled'
  }
  if (action === 'enable') {
    try { localStorage.setItem(key, '1') } catch { saved = false }
  }
  return { id, saved }
}
