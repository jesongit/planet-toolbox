export const seenVersionKey = 'xingjian.toolbox.seenVersion'

export function startupNotice(previous: string | null, current: string) {
  if (!previous || !/^\d+\.\d+\.\d+$/.test(previous)) return 'welcome'
  const before = previous.split('.').map(Number)
  const after = current.split('.').map(Number)
  const index = after.findIndex((n, i) => n !== before[i])
  return index >= 0 && after[index] > before[index] ? 'updated' : null
}

export const screenshotWarning = 'Alt+S 不可用，请检查快捷键占用后重启工具箱。'
export const cookingWarning = 'Alt+E 不可用，请检查快捷键占用后重启工具箱。'
export const backgroundKeys = [
  ['Alt + Q', '呼出工具箱并选中搜索词'],
  ['Alt + E', '在游戏中开始自动烹饪，再按停止'],
  ['Alt + R', '在游戏中开始自动砍树，再按停止'],
  ['Alt + W', '在游戏中导入图鉴或烹饪熟练度'],
  ['Alt + S', '前台游戏截图 · 原尺寸 PNG', '保存到「图片/星笺工具箱」，不录入图鉴'],
]
export const foregroundKeys = [
  ['Alt + Q', '收起工具箱到托盘'],
  ['Tab / Shift + Tab', '在搜索框中向前或向后切换范围'],
  ['Ctrl + K', '选中搜索词'],
  ['↑ / ↓', '选择上一项或下一项'],
  ['Esc', '清空搜索，搜索为空时收起'],
]
