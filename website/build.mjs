import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { join } from 'node:path'
import { renderPage } from './page.mjs'

// 只输出网页实际引用的文件。桌面应用、开发快照和本地验收材料均不打包。
export function buildSite() {
  const html = renderPage(readFileSync('CHANGELOG.md', 'utf8'))
  const files = new Map([
    ['index.html', Buffer.from(html)],
    ['style.css', readFileSync('website/style.css')],
    ['site.js', readFileSync('website/site.js')],
    ['releases.js', readFileSync('website/releases.js')],
    ['images/wordmark.webp', readFileSync('offline/public/brand/brand-wordmark-v3-280.webp')],
    ['images/favicon.webp', readFileSync('offline/public/brand/hyg-favicon-48.webp')],
    ['images/paper.svg', readFileSync('offline/public/brand/paper-texture-0.svg')],
    ['images/star.svg', readFileSync('src/assets/rating/star.svg')],
  ])
  for (const [, path] of html.matchAll(/src="(images\/\d+\.webp)"/g)) {
    if (!files.has(path)) files.set(path, readFileSync('website/' + path))
  }
  return files
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const out = 'artifacts/tasks/pages/public/planet-toolbox'
  const files = buildSite()
  mkdirSync(join(out, 'images'), { recursive: true })
  for (const [path, data] of files) writeFileSync(join(out, path), data)
  console.log('星笺工具箱官网已生成，' + files.size + ' 个文件，输出到 ' + out)
}
