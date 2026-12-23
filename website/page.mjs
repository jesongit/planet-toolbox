const repo = 'https://github.com/jesongit/planet-toolbox'
const download = repo + '/releases/latest/download/toolbox.exe'

const icons = {
  out: 'M6 18 18 6M7 6h11v11',
  next: 'm9 6 6 6-6 6',
  book: 'M12 6Q6 3 2 5v14q5-2 10 1 5-3 10-1V5q-4-2-10 1v14',
  keys: 'M2 5h20v14H2zM6 10h.1M10 10h.1M14 10h.1M18 10h.1M8 14h8',
  history: 'M3 12a9 9 0 1 1 3 7M3 5v7h6m3-5v6l3 2',
  search: 'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6',
  close: 'M6 6l12 12M18 6 6 18',
  check: 'm5 12 4 4L19 6',
  help: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM9.5 9a2.5 2.5 0 1 1 4 2l-1.5 1.5v.5m0 3h.01',
  download: 'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
}

function icon(name) {
  return `<svg class="ico" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="${icons[name]}"/></svg>`
}

const windows = `<svg class="ico" aria-hidden="true" viewBox="0 0 20 20" fill="currentColor">
  <path d="M1 1h8v8H1zM11 1h8v8h-8zM1 11h8v8H1zM11 11h8v8h-8z"/></svg>`
const brand = '<img src="images/wordmark.webp" alt="星布谷星笺"><b>工具箱</b>'
const friend = `<a class="friends" href="https://xbgd.pid.im/" target="_blank" rel="noopener">星布谷星笺 ${icon('out')}</a>`
const image = id => `<img src="images/${id}.webp" alt="">`

const features = [
  [2534, '图鉴手账', '记录收集进度，按星级筛选生物。',
    '在游戏图鉴页按 Alt + W，录入当前画面中能确认的条目。重复录入时保留较高星级。',
    '开启自动录入后，工具箱也会识别右侧的图鉴解锁、星级提升和焕彩个体弹窗。'],
  [2320, '每日清单', '勾选日常任务，每天早上六点重置。',
    '选择要展示的任务，点加号添加自己的日常，拖动任务名调整顺序。北京时间每天 06:00 重置完成状态，保留自定义任务和排序。',
    '按 Alt + Q 呼出工具箱，切回游戏时自动收起。'],
  [2268, '市场行情', '查菜价、寄售和格连商店报价。',
    '在市场查看各个渠道的报价。点击符合条件的星空码，可以从游戏主界面或联机面板前往拜访。',
    '在格连商店按 Alt + W 会直接公开发布昵称、星空码、UID 和商品。'],
  [2110027, '烹饪助手', '查食材、算利润，按轮数自动烹饪。',
    '在菜肴图鉴查看食材、售价、利润和熟练度。在工具页设置轮数，到游戏灶台按 Alt + C 开始，再按一次停止。',
    '轮数设为 0 时会持续烹饪。开启「食材变化是否继续」可能消耗不同食材。'],
  [1453, '星屿探索', '对照星图查找岛屿星位和特产。',
    '在探索页选择星域，点击星图上的岛屿，查看星位说明和当地特产。',
    '也可以用岛名搜索，从结果直接进入星屿详情。'],
  [1765, '快捷工具', '保存原图，设置发酵倒计时。',
    '游戏在前台时按 Alt + S，将原尺寸 PNG 保存到 Windows「图片」下的「星笺工具箱」文件夹。',
    '在工具页设置肥料发酵倒计时，收起到托盘后也能收到提醒。'],
]

const examples = {
  生物: [[41267, '美丽月蝶鱼', '海域 · 白天', 3], [44085, '光明女神闪蝶', '昆虫', 2], [43038, '六腕辐射海星', '海岸生物', 1]],
  菜肴: [[2110328, '梦幻草莓奶蛋糕', '菜肴', 3], [2110027, '时鱼汤', '菜肴', 2], [2110334, '梦幻星莓漫游派', '菜肴', 1]],
  友邻: [[12, '绵朵莉', '友邻'], [11, '蛮蛮', '友邻'], [3, '格连', '友邻']],
  家具: [[1765, '粉红工具箱', '家具'], [1764, '蓝色星球仪', '家具'], [1453, '观穹望远镜', '家具']],
}

const shortcuts = [
  ['Q', '呼出或收起工具箱'], ['W', '按页面录入或公开上架'],
  ['C', '开始或停止自动烹饪'], ['B', '自动购买肉、蛋、奶'],
  ['S', '保存原尺寸游戏截图'], ['F', '备用背包一键丢东西'],
]

function exampleRow(category, [id, name, description, stars]) {
  const mark = stars
    ? `<span aria-hidden="true"><i class="lit">${'★'.repeat(stars)}</i>${'★'.repeat(3 - stars)}</span>`
    : icon('check')
  return `<div data-category="${category}" data-name="${name}"${category === '生物' ? '' : ' hidden'}>
    ${image(id)}<span>${name}<small>${description}</small></span>
    <b role="img" aria-label="${stars ? stars + ' 星' : '已收集'}">${mark}</b>
  </div>`
}

function preview() {
  return `<section class="stage" aria-label="工具箱图鉴示例">
    <div class="back"></div>
    <div class="window">
      <div class="wtop"><span class="brand">${brand}</span><small>界面示例</small></div>
      <label>${icon('search')}
        <input type="search" aria-label="搜索示例图鉴" placeholder="搜索图鉴示例…" autocomplete="off" disabled>
        <kbd>Ctrl K</kbd>
      </label>
      <div class="tabs" role="group" aria-label="图鉴分类">
        ${Object.keys(examples).map(name => `<button disabled aria-pressed="${name === '生物'}">${name}</button>`).join('')}
      </div>
      <div class="list" aria-live="polite">
        ${Object.entries(examples).flatMap(([category, rows]) => rows.map(row => exampleRow(category, row))).join('\n')}
        <p hidden>示例中没有找到该条目，试试「时鱼汤」。</p>
      </div>
    </div>
    <div class="float" aria-hidden="true">${image(44085)}<span>图鉴已录入<b>光明女神闪蝶</b></span>${icon('check')}</div>
  </section>`
}

function card([id, name, description, ...paragraphs]) {
  return `<details>
    <summary><span class="picture">${image(id)}</span>
      <span><strong>${name}</strong><small>${description}</small></span>${icon('next')}
    </summary>
    <div>${paragraphs.map(text => `<p>${text}</p>`).join('')}</div>
  </details>`
}

function escapeText(text) {
  return text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
}

// 取最近两版各条更新的首句，完整说明保留在仓库的更新日志中。
function recentChanges(changelog) {
  const versions = changelog.trim().split(/^(?:#+\s*)?星笺工具箱\s+(\d+\.\d+\.\d+)\s*$/m)
  const updates = []
  for (let i = 1; i < versions.length && updates.length < 2; i += 2) {
    const items = versions[i + 1].split(/\r?\n/).filter(line => line.startsWith('- '))
    if (!items.length) throw Error('缺少更新内容 ' + versions[i])
    updates.push({
      version: versions[i],
      list: items.map(line => `<li>${escapeText(line.slice(2).split(/(?<=。)/)[0])}</li>`).join(''),
    })
  }
  if (!updates.length) throw Error('没有找到星笺工具箱的更新日志')
  return updates
}

export function renderPage(changelog) {
  const updates = recentChanges(changelog)
  return `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="theme-color" content="#f8f3e5">
  <title>星笺工具箱 · 星布谷地 Windows 桌面助手</title>
  <meta name="description" content="下载《星布谷地》玩家自制的 Windows 便携工具箱，搜索图鉴、记录每日任务、查看市场报价和烹饪熟练度。">
  <link rel="icon" href="images/favicon.webp">
  <link rel="stylesheet" href="style.css">
  <script defer src="site.js"></script>
  <script type="module" src="releases.js"></script>
</head>
<body id="top">
  <header>
    <div class="wrap">
      <a class="brand" href="#top">${brand}</a>
      <nav aria-label="主导航">
        <a href="#top" aria-current="location">首页</a><a href="#features">功能一览</a>
        <a href="#keys">快捷键</a><a href="#updates">更新日志</a><a href="#help">常见问题</a>
      </nav>
      <div class="external">${friend}<a href="${repo}" class="git">GitHub ${icon('out')}</a></div>
    </div>
  </header>
  <main class="wrap">
    <div class="hero">
      <div class="copy">
        <a class="pill" href="#updates"><i></i><span data-release>版本记录</span></a>
        <h1>星笺工具箱</h1>
        <p>《星布谷地》玩家的桌面助手。<br>查图鉴、记日常、看行情，按 Alt + Q 随时呼出。</p>
        <div class="actions">
          <a class="primary" href="${download}" data-download>${windows} 下载 Windows 版</a>
          <a class="outline" href="${repo}#readme">${icon('book')} 使用说明</a>
        </div>
        <div class="meta">Windows x64 <i>·</i> 免安装 <i>·</i> 首次启动需联网</div>
      </div>
      ${preview()}
    </div>
    <section id="features">
      <div class="heading">
        <h2><img alt="" src="images/star.svg">常用功能</h2>
        <a href="#keys" data-quick>${icon('keys')} 快捷键速查 ${icon('next')}</a>
      </div>
      <div class="cards">${features.map(card).join('\n')}</div>
    </section>
    <div class="below">
      <section id="keys">
        <h2>${icon('keys')}快捷键</h2>
        <div class="keys">${shortcuts.map(([key, action]) => `<div><span><kbd>Alt</kbd> + <kbd>${key}</kbd></span>${action}</div>`).join('')}</div>
        <p class="warning">格连商店中，Alt + W 会公开发布昵称、星空码、UID 和商品。Alt + B 仅在「杂货小物」页使用。Alt + F 会逐格整组丢出备用背包物品，请先移走要保留的物品。购买和丢东西均可再按一次停止。</p>
      </section>
      <section id="updates">
        <h2>${icon('history')}更新日志</h2>
        <div class="news">
          <div data-versions>
            ${updates.map(({ version, list }) => `<div><b>v${version}</b><ul>${list}</ul></div>`).join('\n')}
          </div>
          <a href="${repo}/blob/main/CHANGELOG.md">完整更新日志 ${icon('out')}</a>
        </div>
      </section>
    </div>
    <section id="help">
      <h2>${icon('help')}常见问题</h2>
      <details open><summary>下载后怎么打开？</summary>将 toolbox.exe 放在可写文件夹，双击运行。程序需要 Windows x64 和 WebView2，会请求管理员权限，请核对来源后再确认。</details>
      <details><summary>需要一直联网吗？</summary>首次启动需要联网下载游戏资料。之后可以离线查阅缓存、记录手账和识别图鉴。市场报价、云端备份和更新需要联网。</details>
      <details><summary>切回游戏后找不到工具箱？</summary>工具箱会自动收起到托盘，按 Alt + Q 可以重新打开。右键点击托盘图标可完全退出。</details>
    </section>
  </main>
  <footer class="wrap">
    <span>星笺工具箱 · 《星布谷地》玩家自制工具</span>
    <span><a href="${repo}">GitHub</a>　友情链接　${friend}</span>
  </footer>
  <dialog aria-labelledby="dialog-title">
    <form method="dialog"><button aria-label="关闭">${icon('close')}</button></form>
    <article></article>
  </dialog>
  <template id="download">
    <h2>${icon('download')}下载星笺工具箱</h2>
    <p>Windows x64 便携版 · toolbox.exe<span data-package></span></p>
    <p>下载到可写文件夹，双击运行。需要 WebView2，首次启动需联网。程序会请求管理员权限，请核对来源后再确认。</p>
    <a class="primary" href="${download}">${icon('download')} 下载最新版</a>
    <a class="history" href="${repo}/releases">历史版本 ${icon('out')}</a>
  </template>
</body>
</html>
`
}
