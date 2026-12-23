import test from 'node:test'
import assert from 'node:assert/strict'
import { buildSite } from '../website/build.mjs'
import { renderPage } from '../website/page.mjs'
import { fetchRelease, parseRelease, summary } from '../website/releases.js'

const site = buildSite()
const html = site.get('index.html').toString()

const published = {
  draft: false, prerelease: false, tag_name: 'v2.0.0', published_at: '2026-12-23T12:00:00Z',
  assets: [{ name: 'toolbox.exe', state: 'uploaded', size: 7000000, browser_download_url: 'https://example.org/' }],
  body: '星笺工具箱 2.0.0\n\n- 第一条。细节。\n- 第二条。\n\n## 星笺工具箱 1.9.0\n- 历史版本。',
}

test('官网只读取本仓库最新正式版，缓存不包含下载地址', async t => {
  const request = t.mock.method(globalThis, 'fetch', async () => Response.json(published))
  const release = await fetchRelease()
  assert.equal(request.mock.calls[0].arguments[0], 'https://api.github.com/repos/jesongit/planet-toolbox/releases/latest')
  assert.equal(release.tag_name, 'v2.0.0')
  assert.equal(release.assets[0].size, 7000000)
  assert.ok(!JSON.stringify(release).includes('example.org'))
  assert.deepEqual(parseRelease(JSON.parse(JSON.stringify(release))), release)
  request.mock.mockImplementation(async () => new Response('', { status: 403 }))
  await assert.rejects(fetchRelease(), /403/)
  request.mock.mockImplementation(async () => { throw new Error('offline') })
  await assert.rejects(fetchRelease(), /offline/)
})

test('官网忽略草稿、预发布、异常标签和未上传完成的程序', () => {
  for (const patch of [
    { draft: true }, { prerelease: true }, { tag_name: 'v2.0.0-beta' }, { tag_name: 'v2.0.0/other' },
    { published_at: null }, { assets: [] }, { assets: [{ name: 'update.json', state: 'uploaded', size: 1 }] },
    { assets: [{ name: 'toolbox.exe', state: 'starter', size: 1 }] },
    { assets: [{ name: 'toolbox.exe', state: 'uploaded', size: 0 }] },
  ]) assert.equal(parseRelease({ ...published, ...patch }), null)
})

test('在线摘要只取当前标签的说明，兼容单版说明、完整日志和空说明', () => {
  assert.deepEqual(summary(published.body, 'v2.0.0'), ['第一条。', '第二条。'])
  assert.deepEqual(summary(published.body, 'v2.1.0'), [])
  assert.deepEqual(summary('- 本次更新。\r\n* 其他修复。', 'v2.0.0'), ['本次更新。', '其他修复。'])
  assert.deepEqual(summary('修复问题。更多内容。', 'v2.0.0'), ['修复问题。'])
  assert.deepEqual(summary('', 'v2.0.0'), [])
})

test('官网在项目子目录下完整加载，只打包页面和引用的图片', () => {
  const base = new URL('https://jesongit.github.io/planet-toolbox/')
  const refs = [
    ...Array.from(html.matchAll(/(?:href|src)="([^"]+)"/g), match => match[1]),
    ...Array.from(site.get('style.css').toString().matchAll(/url\(([^)]+)\)/g), match => match[1]),
  ]
  const expected = new Set(['index.html'])
  for (const ref of refs) {
    if (ref.startsWith('https://')) continue
    if (ref.startsWith('#')) {
      assert.ok(html.includes('id="' + ref.slice(1) + '"'), ref)
      continue
    }
    assert.equal(new URL(ref, base).href, base.href + ref)
    assert.match(ref, /^(?:style\.css|site\.js|releases\.js|images\/[\w-]+\.(?:webp|svg))$/)
    assert.ok(site.get(ref)?.length, ref)
    expected.add(ref)
  }
  assert.deepEqual(new Set(site.keys()), expected)
})

test('官网静态内容保留下载、友链和使用提醒', () => {
  assert.ok(html.includes('href="https://github.com/jesongit/planet-toolbox/releases/latest/download/toolbox.exe"'))
  assert.equal(html.match(/href="https:\/\/xbgd\.pid\.im\/"/g)?.length, 2)
  assert.match(html, /首次启动需联网/)
  assert.match(html, /Alt \+ W 会公开发布昵称、星空码、UID 和商品/)
  assert.match(html, /Alt \+ F 会逐格整组丢出备用背包物品/)
  for (const category of ['生物', '菜肴', '友邻', '家具']) {
    assert.equal(html.split('data-category="' + category + '"').length - 1, 3)
  }
})

test('官网识别更新日志首行及分节标题，转义内容并只展示最近两版', () => {
  const changes = '星笺工具箱 2.0.0\r\n\r\n- A & <B>。详情。\r\n## 星笺工具箱 1.9.0\r\n- 第二版\r\n## 星笺工具箱 1.8.0\r\n- 更早版本'
  const page = renderPage(changes)
  assert.ok(page.includes('v2.0.0'))
  assert.ok(page.includes('A &amp; &lt;B&gt;。</li>'))
  assert.ok(page.includes('第二版'))
  assert.ok(!page.includes('更早版本'))
  assert.throws(() => renderPage(''), /更新日志/)
  assert.throws(() => renderPage('星笺工具箱 1.0.0'), /缺少更新内容/)
})
