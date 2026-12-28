export const settingsPages = {
  personal: '个人',
  general: '常规',
  shortcuts: '快捷键',
  about: '关于',
} as const
export type SettingsPage = keyof typeof settingsPages
const order = Object.keys(settingsPages) as SettingsPage[]

export function nextSettingsPage(current: SettingsPage) {
  return order[(order.indexOf(current) + 1) % order.length]
}
