import { invoke, isTauri } from '@tauri-apps/api/core'
import type { AtlasSort } from './atlas-sort.ts'
import type { SettingsPage } from './settings-pages.ts'

type JournalAction = 'radiant_filter' | 'preview' | 'cancelled' | 'atlas' | 'all' | 'busy'
  | 'account_load' | 'account_migrated' | 'account_saved_uid' | 'account_player' | 'account_pending' | 'account_game_missing'
  | 'account_daily' | 'account_reminder' | 'account_unbound' | 'account_stale' | 'account_loaded' | 'account_saved'
  | 'account_read_failed' | 'account_write_failed' | 'account_schedule_failed' | 'account_blocked'
  | `enhanced_${string}`
  | `settings_${SettingsPage}`
  | `atlas_sort_${AtlasSort}` | 'atlas_quality_full' | 'atlas_quality_partial' | 'atlas_quality_missing'
  | 'badge_max' | 'badge_perfect' | 'badge_saved' | 'badge_unsaved' | 'badge_stale'
  | 'hybrids_search' | 'hybrids_open' | 'hybrids_empty' | 'hybrids_filter' | 'hybrids_all'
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
  return (action: JournalAction, coverage?: { verified:number; outside:number; missing:number; unresolved:number }) => {
    if (isTauri()) void invoke('journal_event', {
      runId, action, elapsedMs: Math.floor(performance.now() - start), ...(coverage && {coverage}),
    }).catch(() => {})
  }
}
