const endpoint = 'https://api.github.com/repos/jesongit/planet-toolbox/releases/latest'
const cacheKey = 'planet-toolbox.site.release.v1'
const interval = 10 * 60 * 1000
const stableTag = /^v(?:0|[1-9]\d{0,4})(?:\.(?:0|[1-9]\d{0,4})){2}$/

// 发布说明可能是单版摘要，也可能包含整份 CHANGELOG。只取当前标签对应的段落。
export function summary(body, tag) {
  const sections = body.trim().split(/^(?:#+[ \t]*)?星笺工具箱[ \t]+v?(\d+\.\d+\.\d+)[ \t]*\r?$/m)
  let text = sections[0]
  if (sections.length > 1) {
    text = ''
    for (let i = 1; i < sections.length; i += 2) {
      if ('v' + sections[i] === tag) text = sections[i + 1]
    }
  }
  const lines = text.split(/\r?\n/).map(s => s.trim()).filter(Boolean)
  const bullets = lines.filter(line => /^[-*] /.test(line))
  return (bullets.length ? bullets : lines.filter(line => !line.startsWith('#')))
    .slice(0, 5).map(line => line.replace(/^[-*] /, '').split(/(?<=。)/)[0])
}

export function parseRelease(data) {
  if (data?.draft !== false || data.prerelease !== false || typeof data.tag_name !== 'string' ||
      !stableTag.test(data.tag_name) || !Array.isArray(data.assets)) return null
  const file = data.assets.find(asset => asset?.name === 'toolbox.exe' && asset.state === 'uploaded')
  if (!Number.isSafeInteger(file?.size) || file.size <= 0) return null
  if (typeof data.published_at !== 'string' || !Number.isFinite(Date.parse(data.published_at))) return null

  // 缓存只保留展示所需字段，不读取远端提供的下载链接。
  return {
    tag_name: data.tag_name, draft: false, prerelease: false, published_at: data.published_at,
    body: typeof data.body === 'string' ? data.body.slice(0, 32000) : '',
    assets: [{ name: 'toolbox.exe', state: 'uploaded', size: file.size }],
  }
}

export async function fetchRelease() {
  const response = await fetch(endpoint, {
    credentials: 'omit', referrerPolicy: 'no-referrer', redirect: 'error',
    signal: AbortSignal.timeout(5000),
  })
  if (!response.ok) throw Error('GitHub HTTP ' + response.status)
  const release = parseRelease(await response.json())
  if (!release) throw Error('未找到可下载的正式版')
  return release
}

function showRelease(release, cached) {
  const tag = release.tag_name
  const badge = document.querySelector('[data-release]')
  badge.textContent = cached ? '上次读取 ' + tag : tag
  const size = (release.assets[0].size / 1048576).toFixed(2)
  const details = cached ? '' : tag + ' · ' + size + ' MiB'
  const template = document.querySelector('#download').content
  template.querySelector('[data-package]').textContent = details
  const open = document.querySelector('dialog [data-package]')
  if (open) open.textContent = details

  const versions = document.querySelector('[data-versions]')
  const previous = [...versions.children].filter(item =>
    item.querySelector('b').textContent.localeCompare(tag, 'en', { numeric: true }) < 0)
  const current = document.createElement('div')
  const title = document.createElement('b')
  const link = document.createElement('a')
  link.href = 'https://github.com/jesongit/planet-toolbox/releases/tag/' + tag
  link.textContent = tag
  title.append(link)
  const time = document.createElement('time')
  time.dateTime = release.published_at
  time.textContent = new Date(release.published_at).toLocaleDateString('zh-CN', { timeZone: 'Asia/Shanghai' })
  const list = document.createElement('ul')
  const notes = summary(release.body, tag)
  if (!notes.length) notes.push('点击版本号查看 GitHub 发布页。')
  for (const text of notes) {
    const li = document.createElement('li')
    li.textContent = text
    list.append(li)
  }
  current.append(title, time, list)
  versions.replaceChildren(current, ...previous.slice(0, 1))
}

function start() {
  let lastCheck = 0
  let saved
  try {
    saved = parseRelease(JSON.parse(localStorage.getItem(cacheKey)))
    if (saved) showRelease(saved, true)
  } catch {
    // 隐私模式或缓存损坏时仍可在线读取。
  }

  async function refresh() {
    if (document.hidden || Date.now() - lastCheck < interval) return
    lastCheck = Date.now()
    try {
      const release = await fetchRelease()
      showRelease(release, false)
      saved = release
      try { localStorage.setItem(cacheKey, JSON.stringify(release)) } catch { /* 缓存可选 */ }
    } catch {
      if (saved) showRelease(saved, true)
      // 首次离线时保留构建时的更新日志和 GitHub 最新版直链。
    }
  }
  refresh()
  document.addEventListener('visibilitychange', refresh)
  setInterval(refresh, interval)
}

if (typeof document !== 'undefined') start()
