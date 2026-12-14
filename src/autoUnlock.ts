import { mergeScan, type UnlockResult } from './capture.ts'

type Marks = Record<string, number>
type Outcome = 'none' | 'cancel' | 'candidate' | 'consumed' | 'saved' | 'existing' | 'error' | 'expired'
type UnlockIO = {
  available: () => boolean
  take: (token: number) => Promise<ArrayBuffer>
  scan: (frame: ArrayBuffer) => Promise<UnlockResult>
  readable: () => Promise<boolean>
  valid: (token: number) => Promise<boolean>
  finish: (token: number, message: string, outcome: Outcome, identity: string, confirmed: boolean) => Promise<boolean>
  marks: () => Marks
  save: (marks: Marks, canCommit: () => Promise<boolean>, radiantKey?: string) => boolean | Promise<boolean>
}

// Identity survives an uncertain frame for deduplication. Only consecutive,
// identical observations can authorize a write. Never keep a captured frame.
type Evidence = {
  token: number; time: number; identity: string; observation: string; initial: number; consumed: boolean
}
const maxGap = 1000
const expired = '自动录入超时\n未能及时确认弹窗，请用 Alt+W 复核'
const unclear = '自动录入未能确认条目\n请让名称和标记完整显示后按 Alt+W'
const readError = '手账读取失败，未自动录入\n请检查手账后重试'
const saveError = '手账保存失败\n请检查手账和存储空间后重试'

export function createAutoUnlock(io: UnlockIO, now = () => performance.now()) {
  let previous: Evidence | undefined
  let active: { token: number; finishing: boolean } | undefined

  function cancel() {
    // Alt+W must not wait for template loading or an unresponsive IPC request.
    const task = active
    active = previous = undefined
    if (task && !task.finishing) void io.finish(task.token, '', 'cancel', '', false).catch(() => false)
  }

  async function receive(token: number) {
    if (!Number.isInteger(token) || token <= 0 || token > 0xffffffff || active?.token === token) return
    if (active) cancel()
    const task = { token, finishing: false }
    active = task
    const time = now()
    const current = () => active === task && io.available() && now() - time <= maxGap
    const prior = previous && token === previous.token + 1 && time-previous.time <= maxGap ? previous : undefined
    previous = undefined
    let confirmed = false, identity = '', message = '', outcome: Outcome = 'none'
    let failure = '自动识别失败\n请重新打开图鉴后按 Alt+W'
    try {
      if (!current()) return
      const frame = await io.take(token)
      if (!current()) return
      const scan = await io.scan(frame)
      confirmed = scan !== undefined
      if (!current() || !scan) return
      // Native holds candidates until the popup leaves. Later success takes
      // precedence over an unreadable first frame or a single observation.
      outcome = 'candidate'
      message = unclear
      if (prior?.consumed) {
        previous = { ...prior, token, time }
        outcome = 'consumed'
        message = ''
      }
      if (scan === 'unresolved' || scan.proficiency || scan.hits.length !== 1) return
      const { key, name, value } = scan.hits[0]
      if (!key || !name || !Number.isInteger(value) || value < 1 || scan.locked?.length) return
      const record = scan.record === true, radiant = scan.radiant === true
      if (radiant) {
        if (record || scan.kind !== 'creatures' || !key.startsWith('creatures:') || value !== 4) return
      } else if (value > (scan.kind === 'creatures' ? 3 : 1)) return
      if (record && (scan.kind !== 'creatures' || value < 2)) return
      identity = `${scan.kind}:${key}`
      const observation = `${identity}:${name}:${value}:${record}`
      const same = prior?.observation === observation
      if (prior?.consumed && prior.identity === identity && (!prior.observation || same || value <= prior.initial)) return
      previous = undefined
      failure = readError
      if (!await io.readable()) throw Error()
      if (!current()) return
      const initial = io.marks()[key] ?? 0
      const evidence = { identity, observation, token, time, initial, consumed: false }
      previous = evidence
      if (!same) {
        outcome = 'candidate'
        message = `自动录入未获连续两帧确认\n${name}，未修改手账`
        return
      }
      outcome = 'expired'
      message = expired
      failure = expired
      if (!await io.valid(token) || !current()) return
      failure = readError
      const latest = io.marks()
      const level = latest[key] ?? 0
      // Do not undo a manual deletion or downgrade during confirmation.
      evidence.consumed = true
      if (initial < prior.initial || level < initial) {
        outcome = 'existing'
        message = `手账已变化，未自动修改\n${name}，保留手动操作`
        return
      }
      if (level >= value) {
        evidence.initial = level
        outcome = 'existing'
        const quality = level === 4 ? '焕彩' : `${level}星`
        const label = scan.kind === 'creatures' ? `${name}，保留${quality}` : name
        message = `手账已有记录，未修改\n${label}`
        return
      }
      const result = mergeScan(scan, latest)
      let invalid = false
      const canCommit = async () => {
        invalid = true
        if (!current() || !await io.valid(token) || !current()) return false
        invalid = false
        return true
      }
      failure = saveError
      if (await io.save(result.marks, canCommit, radiant ? key : undefined)) {
        evidence.initial = value
        outcome = 'saved'
        message = result.message
      } else if (!invalid) {
        outcome = 'error'
        message = saveError
      }
    } catch {
      outcome = failure === expired ? 'expired' : 'error'
      message = failure
      if (active === task && failure === readError) {
        previous = { token, time, identity, observation: '', initial: 0, consumed: true }
      }
    } finally {
      if (active === task) {
        task.finishing = true
        if (!io.available()) {
          outcome = 'cancel'
          message = ''
          previous = undefined
        } else if (!current() && outcome !== 'saved') {
          outcome = 'expired'
          message = expired
        }
        const accepted = await io.finish(token, message, outcome, identity, confirmed).catch(() => false)
        if (active === task) {
          if (!accepted || outcome === 'expired') previous = undefined
          active = undefined
        }
      }
    }
  }
  return { receive, cancel }
}
