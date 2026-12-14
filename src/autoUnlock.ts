import { mergeScan, type Scan } from './capture.ts'

type Marks = Record<string, number>
type UnlockIO = {
  available: () => boolean
  take: (token: number) => Promise<ArrayBuffer>
  scan: (frame: ArrayBuffer, current: () => boolean) => Promise<Scan | undefined>
  valid: (token: number) => Promise<boolean>
  finish: (token: number, message: string) => Promise<boolean>
  marks: () => Marks
  save: (marks: Marks, message: string, canCommit: () => Promise<boolean>, current: () => boolean) => boolean | Promise<boolean>
}

// Keep only the previous popup's identity, never a captured frame or a stale journal snapshot.
type Evidence = Scan['hits'][number] & {
  kind: Scan['kind']; record: boolean; token: number; time: number; consumed: boolean; initial: number
}
const maxGap = 1000

export function createAutoUnlock(io: UnlockIO, now = () => performance.now()) {
  let previous: Evidence | undefined
  let active: { token: number; finishing: boolean } | undefined

  function cancel() {
    // Alt+W must not wait for template loading or an unresponsive IPC request.
    const task = active
    active = previous = undefined
    if (task && !task.finishing) void io.finish(task.token, '').catch(() => false)
  }

  async function receive(token: number) {
    if (!Number.isInteger(token) || token <= 0 || token > 0xffffffff || active?.token === token) return
    if (active) cancel()
    const task = { token, finishing: false }
    active = task
    const time = now()
    const current = () => active === task && io.available() && now() - time <= maxGap
    let message = ''
    try {
      const before = previous
      previous = undefined
      if (!current()) return
      const frame = await io.take(token)
      if (!current()) return
      const scan = await io.scan(frame, current)
      if (!current() || !scan || scan.proficiency || scan.hits.length !== 1) return
      const { key, name, value } = scan.hits[0]
      if (!key || !name || !Number.isInteger(value) || value < 1 || value > (scan.kind === 'creatures' ? 3 : 1)) return
      const record = scan.record === true
      if (record && (scan.kind !== 'creatures' || value < 2)) return
      // Native tokens skip numbers on a break in detection, including disable/re-enable.
      const same = before && token === before.token + 1 && time - before.time <= maxGap &&
        before.key === key && before.name === name && before.kind === scan.kind && before.value === value && before.record === record
      const initial = io.marks()[key] ?? 0
      const evidence = { key, name, value, kind: scan.kind, record, token, time, consumed: false, initial }
      if ((same && (before.consumed || initial < before.initial)) || value <= initial) {
        // An explicit journal deletion must not cause this same continuous banner to re-add itself.
        previous = { ...evidence, consumed: true }
        return
      }
      if (!same) { previous = evidence; return }
      if (!await io.valid(token) || !current()) return
      // 排队保存时还需复核令牌，避免复用旧帧覆盖更新后的手账。
      const latest = io.marks()
      const level = latest[key] ?? 0
      if (level < initial || level >= value) {
        previous = { ...evidence, consumed: true }
        return
      }
      const result = mergeScan(scan, latest)
      const canCommit = async () => current() && await io.valid(token) && current()
      if (result.changed && await io.save(result.marks, result.message, canCommit, current) && current()) {
        previous = { ...evidence, consumed: true }
        message = result.message
      }
    } catch {
      if (active === task) previous = undefined
    } finally {
      if (active === task) {
        task.finishing = true
        const accepted = await io.finish(token, message).catch(() => false)
        if (active === task) {
          if (!accepted) previous = undefined
          active = undefined
        }
      }
    }
  }
  return { receive, cancel }
}
