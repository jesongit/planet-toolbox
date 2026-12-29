// 只记录用户在本机主动确认过的开关。运行中的会话和授权每次都要重新取得。
const key = 'xingjian.toolbox.enhanced.master.v2'
const validUid = (uid: string) => typeof uid === 'string' && /^\d{9}$/.test(uid) && uid !== '000000000'

// 启动时仅决定是否先暂停录入。旧偏好只在对应设备核实后才允许迁移并开启。
export function mayRestoreMaster() {
  try {
    const shared = localStorage.getItem(key)
    if (shared !== null) return shared === '1'
    for (let i = 0; i < localStorage.length; i++) {
      const name = localStorage.key(i)
      if (name && /^xingjian\.toolbox\.enhanced\.master\.v1\.\d{9}$/.test(name) && localStorage.getItem(name) === '1') return true
    }
    return false
  } catch { return true }
}

export function masterEnabled(uid: string) {
  if (!validUid(uid)) return false
  const shared = localStorage.getItem(key)
  if (shared === '0') return false
  const saved = shared ?? localStorage.getItem('xingjian.toolbox.enhanced.master.v1.' + uid)
  if (saved === null) return false
  if (saved !== '1') throw 'storage'
  if (shared === null) localStorage.setItem(key, '1')
  return true
}

export type MasterAction = 'enable' | 'disable' | 'restore'

export function confirmMasterPlayer(uid: string, player: string) {
  if (!validUid(uid)) throw 'invalid_binding'
  if (!validUid(player)) throw 'profile'
}

export async function switchMaster(action: MasterAction, uid: string, current: () => boolean,
  apply: (enabled: boolean) => Promise<number>) {
  const enabled = action !== 'disable'
  if (enabled && (!validUid(uid) || !current())) throw 'invalid_binding'
  let saved = true
  // 只有用户主动切换才更改偏好。关闭时即使暂时无法访问游戏，也应记住选择。
  if (!enabled) {
    try { localStorage.setItem(key, '0') } catch { saved = false }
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
