import { invoke, isTauri } from '@tauri-apps/api/core'
import { dailyKey, readDaily } from './daily.ts'
import { reminderKey, readReminder } from './fertilizer.ts'

type RecordName = 'journal' | 'daily' | 'reminder'
type Backend = {
  read(): Promise<string | null>
  write(expected: string | null, data: string): Promise<void>
}

export class RecordCancelled extends Error {}

const pending = new Set<Promise<unknown>>()
export async function flushRecords() {
  while (pending.size) await Promise.allSettled([...pending])
}

export function trackRecordTask<T>(task: Promise<T>) {
  pending.add(task)
  const remove = () => { pending.delete(task) }
  task.then(remove, remove)
  return task
}

// Native data is authoritative. The original WebView keys are retained for rollback only.
export function createRecord<T>(key: string, parse: (raw: string | null) => T,
  native?: Backend, legacy: () => Pick<Storage, 'getItem' | 'setItem'> = () => localStorage) {
  let raw: string | null = null
  let revision = 0
  let loaded = false
  const marker = key + '.migrated'
  const ready = trackRecordTask((async () => {
    try {
      raw = native ? await native.read() : legacy().getItem(key)
      if (native && raw === null) {
        if (legacy().getItem(marker) !== null) throw Error('本机记录缺失')
        raw = legacy().getItem(key)
        parse(raw)
        if (raw !== null) await native.write(null, raw)
      }
      parse(raw)
      if (native && await native.read() !== raw) throw Error('本机记录读回不一致')
      if (native && raw !== null) markMigrated()
      loaded = true
      return true
    } catch { return false }
  })())

  function markMigrated() {
    // An extra guard if the entire Roaming directory disappears but legacy keys survive.
    try { legacy().setItem(marker, '1') } catch { /* Native records work without WebView storage. */ }
  }
  function read() {
    if (!loaded) throw Error('读取失败，已暂停写入')
    return parse(raw)
  }
  let queue: Promise<unknown> = ready
  function update(change: (current: T) => T, canCommit?: () => boolean | Promise<boolean>) {
    const task = queue.then(async () => {
      if (canCommit && !await canCommit()) throw new RecordCancelled()
      const next = change(read())
      const data = JSON.stringify(next)
      const verified = parse(data)
      if (native) {
        await native.write(raw, data)
        if (raw === null) markMigrated()
      } else {
        if (legacy().getItem(key) !== raw) throw Error('记录已变化')
        legacy().setItem(key, data)
      }
      raw = data
      revision++
      return verified
    })
    queue = task.catch(() => {})
    return trackRecordTask(task)
  }
  return { ready, read, update, settled: () => queue, revision: () => revision }
}

export function openRecord<T>(name: RecordName, key: string, parse: (raw: string | null) => T) {
  return createRecord(key, parse, isTauri() ? {
    read: () => invoke<string | null>('read_record', { name }),
    write: (expected, data) => invoke<void>('write_record', { name, expected, data }),
  } : undefined)
}

// A single queue per file survives switching pages while a save is in flight.
export const dailyRecord = openRecord('daily', dailyKey, readDaily)
export const reminderRecord = openRecord('reminder', reminderKey, readReminder)
