import test from 'node:test'
import assert from 'node:assert/strict'
import { backgroundKeys, foregroundKeys, startupNotice } from '../src/startup.ts'
import { nextSettingsPage, settingsPages } from '../src/settings-pages.ts'

test('设置二级菜单按个人、常规、快捷键、关于循环，与快捷键说明一致', () => {
  let current = 'personal'
  for (const name of ['个人', '常规', '快捷键', '关于']) {
    assert.equal(settingsPages[current], name)
    current = nextSettingsPage(current)
  }
  assert.equal(current, 'personal')
  const global = new Map(backgroundKeys)
  assert.deepEqual([...global.keys()].sort(), [
    'Alt + B', 'Alt + C', 'Alt + F', 'Alt + Q', 'Alt + S', 'Alt + W', 'Alt + W + W', 'Esc',
  ])
  assert.match(global.get('Esc'), /拜访.*自动同意采集/)
  const local = new Map(foregroundKeys)
  assert.match(local.get('Shift + Tab'), /更多.*设置/)
  assert.match(local.get('Esc'), /清空搜索/)
})

test('Alt+S 仅保存前台游戏原图，独立于 Alt+W 录入和工具箱前台快捷键', () => {
  const shots = backgroundKeys.filter(([key]) => key === 'Alt + S')
  assert.equal(shots.length, 1)
  assert.match(shots[0][1], /前台游戏.*原尺寸 PNG/)
  assert.match(shots[0][2], /图片\/星笺工具箱.*不录入图鉴/)
  assert.ok(backgroundKeys.some(([key, text]) => key === 'Alt + W' && text.includes('导入图鉴')))
  assert.ok(foregroundKeys.every(([key]) => key !== 'Alt + S'))
})

test('Alt+C 再按停止烹饪，Alt+Q 独立呼出搜索', () => {
  const bindings = new Map(backgroundKeys.map(([key, ...text]) => [key, text.join(' ')]))
  assert.equal(bindings.size, backgroundKeys.length)
  assert.match(bindings.get('Alt + Q'), /呼出工具箱.*选中搜索词/)
  assert.doesNotMatch(bindings.get('Alt + Q'), /烹饪/)
  assert.match(bindings.get('Alt + C'), /游戏.*自动烹饪.*再按停止/)
  assert.doesNotMatch(bindings.get('Alt + F'), /巡塘|钓鱼|钓竿|斧头|砍树/)
  assert.match(bindings.get('Alt + F'), /备用背包丢东西.*游戏中仅在备用背包内逐格整组丢出.*再按停止/)
  assert.doesNotMatch(bindings.get('Alt + C'), /任意键|点击鼠标|鼠标点击/)
  assert.ok(!bindings.has('Alt + E') && !bindings.has('Alt + R'))
  assert.ok(!bindings.has('Alt + 1'))
})

test('工具箱前台 Alt+Q 收起到托盘，Tab 切换主页面、Shift+Tab 切换图鉴子页，保留聚焦与上下选择', () => {
  assert.deepEqual(foregroundKeys.filter(([key]) => key.includes('Alt')), [['Alt + Q', '收起工具箱到托盘']])
  assert.deepEqual(foregroundKeys.filter(([, text]) => text.includes('页')).map(([key]) => key), ['Tab', 'Shift + Tab'])
  assert.ok(foregroundKeys.some(([key]) => key === 'Ctrl + K'))
  assert.ok(foregroundKeys.some(([key]) => key === '↑ / ↓'))
})

test('首次打开显示快捷键，同版和回退不弹窗，升级按数字比较版本', () => {
  assert.equal(startupNotice(null, '0.2.0'), 'welcome')
  assert.equal(startupNotice('0.2.0', '0.2.0'), null)
  assert.equal(startupNotice('0.10.0', '0.9.9'), null)
  for (const next of ['0.9.10', '0.10.0', '1.0.0']) {
    assert.equal(startupNotice('0.9.9', next), 'updated')
  }
})

test('双按录入与单按共用 Alt+W，提示退出方式、互斥和公开上架', () => {
  const [, title, detail] = backgroundKeys.find(([key]) => key === 'Alt + W + W')
  assert.match(title, /持续录入.*Alt\+W 退出/)
  assert.match(detail, /暂停其他快捷键和自动操作.*公开上架.*只发一次/)
})
