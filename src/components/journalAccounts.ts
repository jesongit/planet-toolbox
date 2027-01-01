import type { InjectionKey } from 'vue'
import { accountTools, dailyRecord, openJournalOwner, openRecord, reminderRecord, validAccount } from '../records.ts'
import type { journalTrace } from '../journal-actions.ts'
import type { LocalProfile } from '../shop-publish.ts'

// undefined 使用设置里的 UID，空串表示本轮游戏身份仍待核实。
export const selectJournalKey: InjectionKey<(player?: string, verify?: () => Promise<boolean>) => Promise<boolean>> = Symbol('selectJournal')
export const playerWaitKey: InjectionKey<(reason: unknown) => void> = Symbol('playerWait')
export const journalProfileKey: InjectionKey<() => LocalProfile | undefined> = Symbol('journalProfile')
export const bindMessage = '请先在「设置 → 个人」填写 UID'
export function pendingMessage(reason: unknown) {
  switch (reason) {
    case 'missing': return '未检测到游戏，请启动游戏或关闭增强辅助'
    case 'multiple': return '检测到多个游戏客户端，请只保留一个'
    case 'access': return '无法读取游戏，已暂停录入'
    case 'world': case 'loading': case 'profile': return '等待进入游戏，已暂停录入'
    default: return '等待确认登录玩家，已暂停录入'
  }
}

type JournalIdentity = { gameRecord?: { uid: string }; accountProfile?: { uid: string } }

export function checkJournalOwner(data: JournalIdentity, uid: string) {
  if ((data.gameRecord && data.gameRecord.uid !== uid) || (data.accountProfile && data.accountProfile.uid !== uid))
    throw Error('手账归属不一致')
}

export function journalAccounts<T extends JournalIdentity>(parse: (raw: string | null) => T) {
  const key = 'xingjian.toolbox.journal.v1'
  const owner = openJournalOwner()
  const original = openRecord('journal', key, parse)
  const legacyReady = Promise.all([original.ready, dailyRecord.ready, reminderRecord.ready]).then(results => results.every(Boolean))
  const ready = Promise.all([owner.ready, legacyReady]).then(results => results.every(Boolean))

  // 原件保留在原路径，只一次性确定归属。后续账号永远不会再读旧 WebView 键。
  async function migrate(saved: string, log: ReturnType<typeof journalTrace>) {
    if (!await owner.ready || !await original.ready) throw Error('手账归属读取失败')
    const existing = owner.read()?.uid
    // 旧版换个人 UID 不会修改已同步的游戏记录。归属已登记时只核对，绝不改写。
    const data = original.read()
    const uid = existing ?? data.gameRecord?.uid ?? data.accountProfile?.uid ?? saved
    checkJournalOwner(data, uid)
    if (!existing) {
      if (!validAccount(saved) || !await legacyReady) throw Error('旧手账无法迁移')
      await owner.update(current => current ?? { uid })
      log('account_migrated')
    }
    return owner.read()!.uid
  }
  function records(uid: string, first: string) {
    const tools = accountTools(uid, uid === first)
    const store = uid === first ? original : openRecord(`journal-${uid}`, key + '.' + uid, parse)
    return { ...tools, store }
  }
  const sessions = new Map<string, ReturnType<typeof records>>()
  let migration: Promise<string> | undefined
  async function open(saved: string, uid: string, log: ReturnType<typeof journalTrace>) {
    if (!validAccount(saved) || !validAccount(uid)) throw Error('无效 UID')
    const first = await (migration ??= migrate(saved, log))
    let data = sessions.get(uid)
    if (!data) {
      data = records(uid, first)
      sessions.set(uid, data)
    }
    const stores = [data.store, data.daily, data.reminder]
    if (!(await Promise.all(stores.map(s => s.ready))).every(Boolean)) throw Error('手账读取失败')
    await Promise.all(stores.map(s => s.settled()))
    // 即使从 B 返回 A 也产生新的引用，使第一次在 A 打开的预览失效。
    return { ...data }
  }
  return { open, ready }
}
