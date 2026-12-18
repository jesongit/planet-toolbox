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

// 正常启动可以使用默认值，但清理历史备份前必须确认原有设置没有损坏。
// 缺少某个键是首次使用或旧版本的正常情况。只读检查，不迁移、不回写。
export function savedSettingsValid(): boolean {
  try {
    const read = (name: string) => localStorage.getItem(`xingjian.toolbox.${name}`)
    const theme = read('theme'), opacity = read('opacity')
    if (theme !== null && theme !== 'day' && theme !== 'night') return false
    if (opacity !== null && !(Number(opacity) >= 30 && Number(opacity) <= 100)) return false
    for (const name of ['island', 'pinned']) {
      const value = read(name)
      if (value !== null && value !== 'true' && value !== 'false') return false
    }
    const prefs = JSON.parse(localStorage.getItem(preferencesKey) ?? '{}')
    if (!prefs || typeof prefs !== 'object' || Array.isArray(prefs) ||
      ('showRecent' in prefs && typeof prefs.showRecent !== 'boolean') ||
      ('minutes' in prefs && ![5, 10, 15].includes(prefs.minutes))) return false
    const shop = read('shop.buy')
    if (shop !== null) {
      const config = JSON.parse(shop)
      const choices = ['meat', 'egg', 'milk']
      if (!Number.isInteger(config.count) || config.count < 0 || config.count > 999999 ||
        !choices.every(key => typeof config[key] === 'boolean') || !choices.some(key => config[key])) return false
    }
    const profile = JSON.parse(read('shop.profile') ?? '{}')
    return !!profile && typeof profile === 'object' && !Array.isArray(profile) &&
      ['nick', 'starCode', 'uid', 'recognizedNick'].every(key => !(key in profile) || typeof profile[key] === 'string') &&
      (!('reviewed' in profile) || typeof profile.reviewed === 'boolean')
  } catch { return false }
}
