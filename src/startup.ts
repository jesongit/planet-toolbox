export const seenVersionKey = 'xingjian.toolbox.seenVersion'

export function startupNotice(previous: string | null, current: string) {
  if (!previous || !/^\d+\.\d+\.\d+$/.test(previous)) return 'welcome'
  const before = previous.split('.').map(Number)
  const after = current.split('.').map(Number)
  const index = after.findIndex((n, i) => n !== before[i])
  return index >= 0 && after[index] > before[index] ? 'updated' : null
}

export const screenshotWarning = 'Alt+S 被占用，请检查后重启'
export const cookingWarning = 'Alt+C 被占用，请检查后重启'
export const backgroundKeys = [
  ['Alt + Q', '呼出工具箱并选中搜索词', '已置顶并显示时，按一次收起，再按呼出'],
  ['Alt + C', '游戏中自动烹饪，再按停止'],
  ['Alt + F', '备用背包丢东西，再按停止', '游戏中仅在备用背包内逐格整组丢出，再按停止'],
  ['Alt + B', '杂货小物页购买，再按停止'],
  ['Alt + W', '导入图鉴等或公开上架商品'],
  ['Alt + W + W', '持续录入，Alt+W 退出', '按住 Alt 快按两次 W，暂停其他快捷键和自动操作。商店会自动公开上架，同页只发一次'],
  ['Alt + S', '前台游戏截图 · 原尺寸 PNG', '保存到「图片/星笺工具箱」，不录入图鉴'],
  ['Esc', '停止拜访或自动同意采集'],
]
export const foregroundKeys = [
  ['Alt + Q', '收起工具箱到托盘'],
  ['Tab', '切换主页面'],
  ['Shift + Tab', '切换更多或设置的子页签'],
  ['Ctrl + K', '选中搜索词'],
  ['↑ / ↓', '选择上一项或下一项'],
  ['Esc', '清空搜索，未置顶且为空时收起'],
]
