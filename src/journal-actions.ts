import { invoke, isTauri } from '@tauri-apps/api/core'

type JournalAction = 'radiant_filter' | 'preview' | 'cancelled' | 'atlas' | 'all' | 'busy'
  | 'hybrids_open' | 'hybrids_empty' | 'hybrids_filter' | 'hybrids_all'
  | 'unreadable' | 'changed' | 'daily' | 'reminder' | 'schedule' | 'journal' | 'saved'
  | 'daily_failed' | 'reminder_failed' | 'schedule_failed' | 'journal_failed'
  | 'restored' | 'rollback_failed'

export type ResetRequest = {
  count: number
  cancel(): void
  confirm(all: boolean): Promise<void>
}

let sequence = 0
export function journalTrace() {
  const runId = ++sequence
  const start = performance.now()
  return (action: JournalAction) => {
    if (isTauri()) void invoke('journal_event', {
      runId, action, elapsedMs: Math.floor(performance.now() - start),
    }).catch(() => {})
  }
}
