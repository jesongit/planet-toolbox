import { onScopeDispose, ref, shallowRef, watch } from 'vue'
import { backupProfile, encodeJournal, profileUnchanged, type Marks } from './backup.ts'
import { readLocalProfile } from './shop-publish.ts'
import { validAccount } from './records.ts'
import { journalTrace } from './journal-actions.ts'
import type { enhancedNotices } from './enhanced-notice.ts'
import { botPreview, type BotJournal } from './qq-sync.ts'
import type { Item } from './catalog-core.ts'
import { forAccount, readExtras, type CollectionExtras, type GameRecord } from './collection-extras.ts'

const key = 'xingjian.toolbox.enhanced.qq.v1'
type Binding = { uid: string; fertilizer: boolean; offline: boolean; until: number }
type Trace = ReturnType<typeof journalTrace>
type Preview = ReturnType<typeof botPreview>
export type QqLine = { text: string; style: 'text' | 'bold' | 'quote' | 'item' }
export type QqMessage = string | { title: string; lines: QqLine[]; ownerUid?: string }
type Options = {
  session(): number
  deadline(): number | null
  marks(): Marks
  gameRecord(): GameRecord | undefined
  canShare(): boolean
  resetting(): boolean
  items: Item[]
  bind(args: { uid: string }): Promise<{ code: string; expires_in: number }>
  cancelBind(args: { uid: string }): Promise<void>
  accounts(args: { exclude: string[] }): Promise<string[]>
  verify(args: { uid: string }): Promise<{ offline: boolean; expires_in: number }>
  preview(args: { session: number; uid: string }): Promise<BotJournal>
  sync(args: { session: number; uid: string; revision: string; token: string; extras?: CollectionExtras }): Promise<void>
  notify(args: { session: number; uid: string; message: QqMessage; feature?: 'tracking' }): Promise<void>
  show: ReturnType<typeof enhancedNotices>['show']
}

const errors = {
  uid: '请在「设置 → 个人」填写 9 位数字 UID，不能全为零',
  profile: '请核对昵称和星空码，两项都可以留空',
  journal: '手账暂不可用，请先核对本机记录',
  changed: '个人信息或手账已变化，请重新核对',
  account_changed: '游戏账号已变化，请重新核对手账',
  storage: '无法读写本机 QQ 群设置，请检查存储',
  disabled: '增强辅助已关闭',
  invalid_request: '请核对 UID 和个人信息',
  invalid_backup: '机器人无法读取这份手账，请核对名片和图鉴',
  outdated_bot: '请更新并重启 Bot，再同步收藏记录',
  payload_too_large: '手账超出机器人接收上限',
  unsupported_media_type: '机器人接口不兼容',
  not_found: '机器人接口不可用',
  method_not_allowed: '机器人接口不兼容',
  recipient_unavailable: '无法投递，请检查群开关、成员状态或重新绑定',
  rate_limited: '请求或额度已达上限，请稍后再试',
  codes_exhausted: '暂无可用的临时码，请稍后再试',
  bot_offline: '群机器人未连接 QQ',
  network: '无法连接群机器人',
  request_timeout: '机器人接收请求超时',
  timeout: '请求超时',
  internal_error: '机器人服务异常',
  send_failed: '机器人未确认发送结果',
  send_timeout: '机器人发送超时',
  invalid_binding: '群绑定已失效，请重新绑定',
  unbound: '请先绑定 QQ 群',
  pending: '等待群内认领',
  conflict: 'Bot 资料已变化，请重新对比后确认',
  unknown: '未收到有效回执',
}
const reason = (e: unknown): keyof typeof errors =>
  typeof e === 'string' && Object.hasOwn(errors, e) ? e as keyof typeof errors : 'unknown'
const validUid = (uid: unknown): uid is string => typeof uid === 'string' && /^[0-9]{9}$/.test(uid) && uid !== '000000000'

export function useQqGroup(options: Options) {
  const binding = shallowRef<Binding>()
  const draft = shallowRef<{ uid: string }>()
  const status = ref(''), command = ref(''), hint = ref('')
  const pending = ref(false), listening = ref(true), expires = ref(0)
  const comparison = shallowRef<Preview>(), comparing = ref(false), sending = ref(false)
  let log: Trace, syncLog: Trace
  let uid = readLocalProfile()?.uid
  let alive = true, generation = 0, syncId = 0
  let verifyTimer: ReturnType<typeof setTimeout> | undefined
  let expiryTimer: ReturnType<typeof setTimeout> | undefined
  let leaseTimer: ReturnType<typeof setTimeout> | undefined

  function feedback(trace: Trace, message: string, progress = false) {
    status.value = message
    options.show(trace, 'qq', message, progress)
  }
  function finish() {
    clearTimeout(expiryTimer)
    draft.value = undefined
    command.value = hint.value = ''
    pending.value = false
  }
  function stop(trace: Trace, error: unknown) {
    const code = reason(error)
    trace(`enhanced_qq_${code}`)
    feedback(trace, errors[code])
  }
  function withdraw() {
    clearTimeout(verifyTimer)
    clearTimeout(leaseTimer)
    generation++
    binding.value = undefined
  }
  function invalid(error: unknown) {
    if (error !== 'invalid_binding' && error !== 'unbound') return false
    const rejected = binding.value?.uid
    withdraw()
    finish()
    if (rejected && started) void verify(rejected)
    return true
  }
  function verified() {
    const saved = binding.value
    return saved && saved.until > Date.now() && validAccount(uid) && readLocalProfile()?.uid === uid ? saved.uid : ''
  }
  function profileChanged() {
    const current = readLocalProfile()?.uid
    if (current === uid) return
    uid = current
    status.value = ''
    if (prepared || comparing.value) clearComparison()
    if (draft.value) {
      if (pending.value || command.value) void options.cancelBind({ uid: draft.value.uid }).catch(() => {})
      finish()
      stop(log, 'changed')
    }
    journalTrace()('enhanced_qq_account_changed')
    if (!validAccount(uid)) return withdraw()
    if (started) void verify()
  }
  let started = false
  function start() {
    if (started) return
    started = true
    return verify()
  }
  // 只信任原生端校验的设备凭据与离线期限。本地存储只提供用户选择。
  async function verify(rejected?: string) {
    if (!validAccount(uid) || !alive || pending.value) return
    const personal = uid, id = ++generation, claiming = !!command.value
    const trace = claiming ? log : journalTrace()
    clearTimeout(verifyTimer)
    trace('enhanced_qq_verify')
    const current = () => id === generation && alive && readLocalProfile()?.uid === personal
    try {
      // 认领时仅接受此次申请的 UID。正常启动和续期只核实本机持有的凭据。
      let account = '', until = 0, offline = false
      const preferred = claiming ? draft.value?.uid : binding.value?.uid ?? personal
      const tried = new Set<string>(rejected ? [rejected] : [])
      let failure: unknown = 'unbound'
      const check = async (candidate: string | undefined) => {
        if (!validUid(candidate) || tried.has(candidate) || !current()) return
        tried.add(candidate)
        const start = Date.now()
        try {
          const result = await options.verify({ uid:candidate })
          if (typeof result?.offline !== 'boolean' || !Number.isSafeInteger(result.expires_in) ||
              result.expires_in <= 0 || result.expires_in > 86400) throw 'unknown'
          until = start + result.expires_in * 1000
          if (until <= Date.now() || (claiming && result.offline)) throw 'invalid_binding'
          account = candidate
          offline = result.offline
        } catch (error) {
          if (claiming) throw error
          if (failure === 'unbound' || (error !== 'unbound' && error !== 'invalid_binding')) failure = error
        }
      }
      await check(preferred)
      if (!account && !claiming && current()) {
        const candidates = await options.accounts({ exclude:[...tried] })
        if (!Array.isArray(candidates)) throw 'storage'
        for (const other of candidates) {
          if (!current()) return
          await check(other)
          if (account) break
        }
      }
      if (!current()) return
      if (!account) throw failure
      if (account !== personal) trace('enhanced_qq_fallback')
      const old = binding.value
      let fertilizer = old?.fertilizer ?? false
      let unreadable = false
      if (!old) {
        try {
          const raw = localStorage.getItem(key)
          if (raw === null) fertilizer = true
          else {
            const saved = JSON.parse(raw)
            if (typeof saved?.uid !== 'string' || !validUid(saved.uid) || typeof saved.fertilizer !== 'boolean') throw Error()
            fertilizer = saved.fertilizer
          }
          trace(fertilizer ? 'enhanced_qq_on' : 'enhanced_qq_off')
        } catch {
          unreadable = true
          trace('enhanced_qq_storage')
        }
      }
      binding.value = { uid: account, offline, until, fertilizer }
      trace(offline ? 'enhanced_qq_offline' : 'enhanced_qq_verified')
      if (claiming) {
        finish()
        feedback(trace, '已核实 QQ 群绑定')
      } else if (!old || old.uid !== account || old.offline !== offline) {
        status.value = ''
      }
      if (unreadable) feedback(trace, '群提醒设置无法读取，已暂停群内肥料提醒')
      clearTimeout(leaseTimer)
      leaseTimer = setTimeout(() => {
        if (binding.value?.until !== until) return
        binding.value = undefined
        const end = journalTrace()
        end('enhanced_qq_expired')
        feedback(end, '绑定验证已过期，增强辅助已停用')
      }, until - Date.now())
      verifyTimer = setTimeout(verify, Math.min(offline ? 60000 : 300000, until - Date.now()))
    } catch (e) {
      if (!current()) return
      const code = reason(e)
      if (code === 'pending' && claiming) {
        if (command.value && expired()) return
        if (hint.value !== errors.pending) trace('enhanced_qq_pending')
        hint.value = errors.pending
        verifyTimer = setTimeout(verify, 4000)
        return
      }
      const previous = !!binding.value || claiming
      binding.value = undefined
      if (code === 'invalid_binding' || code === 'unbound') {
        withdraw()
        if (claiming) finish()
        if (previous) stop(trace, code)
        else trace(`enhanced_qq_${code}`)
        if (claiming) void recoverBinding(personal)
      } else {
        if (previous && status.value !== errors[code]) stop(trace, code)
        else trace(`enhanced_qq_${code}`)
        status.value = errors[code]
        verifyTimer = setTimeout(verify, 60000)
      }
    }
  }

  function open() {
    if (draft.value) return
    profileChanged()
    log = journalTrace()
    log('enhanced_qq_prompt')
    if (!uid || !validUid(uid)) return stop(log, 'uid')
    draft.value = { uid }
    feedback(log, '绑定前请核对 UID')
  }
  async function recoverBinding(account: string) {
    const id = generation, trace = log, message = status.value
    try { await options.cancelBind({ uid: account }) }
    catch { if (id === generation) stop(trace, 'storage'); return }
    if (id !== generation || !alive || draft.value || !started) return
    await verify()
    if (alive && !draft.value && generation === id + 1 && !status.value) status.value = message
  }
  async function cancel() {
    if (!draft.value) return
    const account = draft.value.uid
    const issued = !!command.value
    const abandon = issued || pending.value
    const message = issued ? '已停止本机验证，请勿继续使用临时码'
      : pending.value ? '已关闭绑定窗口，已发出的申请无法撤回' : '已取消绑定'
    finish()
    log('enhanced_qq_cancelled')
    feedback(log, message)
    if (abandon) {
      withdraw()
      await recoverBinding(account)
    }
  }
  function expired() {
    if (Date.now() < expires.value) return false
    const account = draft.value?.uid
    withdraw()
    finish()
    log('enhanced_qq_expired')
    feedback(log, '临时码已过期，请重新获取')
    if (account) void recoverBinding(account)
    return true
  }
  async function issue() {
    const current = draft.value
    if (!current || command.value || pending.value) return
    pending.value = true
    feedback(log, '正在生成绑定指令', true)
    try {
      if (readLocalProfile()?.uid !== current.uid) throw 'changed'
      log('enhanced_qq_bind_post')
      const start = Date.now()
      withdraw()
      const reply = await options.bind({ uid: current.uid })
      if (!alive || readLocalProfile()?.uid !== current.uid) return
      if (draft.value !== current) return
      if (typeof reply?.code !== 'string' || !/^[0-9]{4}$/.test(reply.code) ||
        !Number.isInteger(reply.expires_in) || reply.expires_in < 1 || reply.expires_in > 1800) throw 'unknown'
      expires.value = start + reply.expires_in * 1000
      if (expired()) return
      expiryTimer = setTimeout(expired, expires.value - Date.now())
      command.value = '/xgbd ' + reply.code
      pending.value = false
      log('enhanced_qq_issued')
      feedback(log, '指令已生成，等待群内认领')
      verifyTimer = setTimeout(verify, 2500)
    } catch (error) {
      if (draft.value !== current) return
      finish()
      stop(log, error)
      await recoverBinding(current.uid)
    }
  }
  async function copy() {
    const current = draft.value
    if (!current || !command.value || expired()) return
    let copied = false
    try { await navigator.clipboard.writeText(command.value); copied = true } catch { /* 可手动选择指令 */ }
    if (draft.value !== current) return
    hint.value = copied ? '已复制，请在目标群发送' : '复制失败，请手动复制上方指令'
    log(copied ? 'enhanced_qq_copied' : 'enhanced_qq_copy_failed')
    options.show(log, 'qq', hint.value)
  }
  // 确认时只允许提交已对比过的本机数据，Bot 在同一事务内核对 revision。
  let prepared: { session: number; profile: NonNullable<ReturnType<typeof readLocalProfile>>; marks: Marks; token: string
    record?: GameRecord; extras?: CollectionExtras } | undefined
  function clearComparison() {
    syncId++
    comparison.value = prepared = undefined
    comparing.value = sending.value = false
  }
  function cancelComparison() {
    if (sending.value || !comparison.value) return
    clearComparison()
    syncLog('enhanced_qq_cancelled')
    feedback(syncLog, '已取消同步到 Bot')
  }
  function checkSource(session: number, profile: NonNullable<ReturnType<typeof readLocalProfile>>, marks: Marks, record?: GameRecord) {
    if (!session || session !== options.session() || verified() !== profile.uid) throw 'disabled'
    if (options.resetting() || !options.canShare()) throw 'journal'
    if (options.marks() !== marks || options.gameRecord?.() !== record || !profileUnchanged(profile)) throw 'changed'
  }
  async function compare() {
    if (comparison.value || comparing.value || sending.value) return
    const id = ++syncId
    const trace = syncLog = journalTrace()
    trace('enhanced_qq_preview')
    comparing.value = true
    try {
      const session = options.session(), profile = readLocalProfile(), marks = options.marks()
      const record = options.gameRecord?.()
      if (!profile) throw 'storage'
      checkSource(session, profile, marks, record)
      const local = forAccount(record, profile.uid)
      const extras = local && readExtras(local)
      try {
        backupProfile(profile)
        if (/[\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}]/u.test(profile.nick)) throw Error()
      } catch { throw 'profile' }
      feedback(trace, '正在对比本机和 Bot 资料', true)
      const remote = await options.preview({ uid: profile.uid, session })
      if (id !== syncId) return
      checkSource(session, profile, marks, record)
      const result = botPreview(remote, profile, marks, options.items, extras)
      trace(extras ? 'enhanced_qq_extras' : 'enhanced_qq_marks_only')
      if (!result.total) {
        trace('enhanced_qq_unchanged')
        return feedback(trace, extras?.score === undefined
          ? '已核对的记录一致，未同步收藏值\n请先从游戏同步' : '本机与 Bot 一致，无需同步')
      }
      trace('enhanced_qq_encode')
      const { token } = await encodeJournal(marks, profile).catch(() => { throw 'invalid_backup' })
      if (id !== syncId) return
      checkSource(session, profile, marks, record)
      prepared = { token, session, profile, marks, record, extras }
      comparison.value = result
      trace('enhanced_qq_compared')
      feedback(trace, `Bot 将变更 ${result.total} 项，等待确认`)
    } catch (error) {
      if (id !== syncId) return
      invalid(error)
      stop(trace, error)
    } finally { if (id === syncId) comparing.value = false }
  }
  async function sync() {
    if (!comparison.value || !prepared || sending.value) return
    const { session, profile, marks, token, record, extras } = prepared
    const id = syncId, trace = syncLog
    sending.value = true
    try {
      checkSource(session, profile, marks, record)
      trace('enhanced_qq_sync_post')
      feedback(trace, '正在同步到 Bot', true)
      await options.sync({ session, uid:profile.uid, token, revision:comparison.value.revision, ...(extras && { extras }) })
      if (id !== syncId) return
      trace('enhanced_qq_saved')
      feedback(trace, profileUnchanged(profile) && marks === options.marks() && record === options.gameRecord?.()
        ? 'Bot 已确认同步' : 'Bot 已同步确认时的资料，本机有新变化')
    } catch (error) {
      if (id !== syncId) return
      invalid(error)
      stop(trace, error)
    } finally { if (id === syncId) clearComparison() }
  }
  function toggle() {
    const trace = journalTrace()
    trace('enhanced_qq_toggle')
    if (!options.session()) return stop(trace, 'disabled')
    const old = binding.value
    if (!old || verified() !== old.uid) return stop(trace, 'changed')
    const fertilizer = !old.fertilizer
    try {
      localStorage.setItem(key, JSON.stringify({ uid: old.uid, fertilizer }))
      binding.value = { ...old, fertilizer }
    } catch (error) {
      if (fertilizer) return stop(trace, 'storage')
      binding.value = { ...old, fertilizer: false }
      trace('enhanced_qq_storage')
      return feedback(trace, '本次已关闭群提醒，设置未保存，重启后请核对')
    }
    trace(fertilizer ? 'enhanced_qq_on' : 'enhanced_qq_off')
    feedback(trace, fertilizer ? '已开启群内肥料提醒' : '已关闭群内肥料提醒')
  }

  async function notify(session: number, message: QqMessage, trace: Trace, feature?: 'tracking') {
    const account = verified()
    if (!session || options.session() !== session || !account) throw 'disabled'
    trace('enhanced_qq_notify_post')
    try {
      await options.notify({ session, uid: account, message, ...(feature && { feature }) })
    } catch (error) {
      if (session === options.session() && account === verified() && invalid(error)) {
        feedback(trace, errors[reason(error)])
      }
      throw error
    }
  }
  function notifyError(trace: Trace, error: unknown) {
    const code = reason(error)
    trace(`enhanced_qq_${code}`)
    return errors[code]
  }

  // 只接收本轮倒计时的首次到期事件。关闭期间错过的提醒不补发，未知结果也不重试。
  let armed: number | undefined
  watch([options.deadline, options.session, () => binding.value?.fertilizer, listening], ([end, session, enabled, ready]) => {
    armed = ready && session && enabled && end && end > Date.now() ? end : undefined
  }, { immediate: true, flush: 'sync' })
  async function due(end: number) {
    if (end !== armed || end !== options.deadline() || end > Date.now()) return
    armed = undefined
    const trace = journalTrace()
    trace('enhanced_qq_due')
    const session = options.session(), saved = binding.value
    if (!session || !saved?.fertilizer) return stop(trace, 'disabled')
    if (options.resetting()) {
      trace('enhanced_qq_busy')
      return feedback(trace, '正在更新本机记录，跳过本次群提醒')
    }
    if (verified() !== saved.uid) return stop(trace, 'changed')
    feedback(trace, '正在发送群内肥料提醒', true)
    try {
      await notify(session, { title: '肥料提醒', lines: [{ style: 'text', text: '肥料发酵完成了' }] }, trace)
      trace('enhanced_qq_sent')
      if (verified() === saved.uid && session === options.session()) feedback(trace, '群内肥料提醒已发送')
    } catch (error) {
      const message = notifyError(trace, error)
      if (verified() === saved.uid && session === options.session()) feedback(trace, '群内肥料提醒未确认，请核对群消息\n' + message)
    }
  }
  function listenerFailed() {
    listening.value = false
    const trace = journalTrace()
    trace('enhanced_qq_listener_failed')
    if (binding.value) options.show(trace, 'qq', '群提醒服务连接失败，请重启工具箱')
  }
  window.addEventListener('shop-profile', profileChanged)
  watch([options.session, options.canShare], ([id, share]) => {
    if ((!id || !share) && (prepared || comparing.value) && !sending.value) {
      syncLog('enhanced_qq_cancelled')
      status.value = ''
      clearComparison()
    }
  }, { flush: 'sync' })
  onScopeDispose(() => {
    alive = false
    window.removeEventListener('shop-profile', profileChanged)
    if (draft.value) log('enhanced_qq_cancelled')
    finish()
    withdraw()
    clearComparison()
  })
  return { binding, draft, command, expires, status, hint, pending, listening, open, issue, copy, cancel,
    start, verify, verified, invalid, notify, notifyError, toggle, due, listenerFailed,
    comparison, comparing, sending, compare, sync, cancelComparison }
}
