import type { Scope } from './model.ts'

export interface Preferences {
  startup: Scope
  showRecent: boolean
  minutes: 5 | 10 | 15
}
export const preferencesKey = 'xingjian.toolbox.preferences.v1'
export function parsePreferences(raw: string | null): Preferences {
  let data
  try { data = JSON.parse(raw ?? '{}') } catch { /* 旧设置损坏时使用默认值 */ }
  return {
    startup: ['all', 'market', 'life', 'cooking', 'furniture'].includes(data?.startup) ? data.startup : 'all',
    showRecent: data?.showRecent !== false,
    minutes: [5, 10, 15].includes(data?.minutes) ? data.minutes : 5,
  }
}
