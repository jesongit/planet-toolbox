export interface Preferences {
  showRecent: boolean
  minutes: 5 | 10 | 15
}
export const preferencesKey = 'xingjian.toolbox.preferences.v1'
export function parsePreferences(raw: string | null): Preferences {
  let data
  try { data = JSON.parse(raw ?? '{}') } catch { /* 旧设置损坏时使用默认值 */ }
  return {
    showRecent: data?.showRecent !== false,
    minutes: [5, 10, 15].includes(data?.minutes) ? data.minutes : 5,
  }
}
