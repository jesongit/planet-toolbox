import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync, readdirSync } from 'node:fs'
import { test } from 'node:test'

const read = path => readFileSync(new URL(`../${path}`, import.meta.url))
const json = path => JSON.parse(read(path))
const hash = bytes => createHash('sha256').update(bytes).digest('hex')
const { rows } = json('.catalog/items.json')
const market = json('.catalog/market.json')
const directory = Object.values(market).flatMap(group => Object.values(group))

function dimensions(bytes) {
  assert.equal(bytes.toString('ascii', 0, 4), 'RIFF')
  assert.equal(bytes.readUInt32LE(4) + 8, bytes.length)
  assert.equal(bytes.toString('ascii', 8, 12), 'WEBP')
  const format = bytes.toString('ascii', 12, 16)
  if (format === 'VP8X') return [bytes.readUIntLE(24, 3) + 1, bytes.readUIntLE(27, 3) + 1]
  assert.equal(format, 'VP8 ')
  return [bytes.readUInt16LE(26) & 16383, bytes.readUInt16LE(28) & 16383]
}

test('离线快照覆盖九类条目、三类市场，保留原始缺图状态', () => {
  assert.equal(rows.length, 2887)
  assert.equal(rows.filter(x => x.icon).length, 2788)
  assert.deepEqual(Object.fromEntries(Object.entries(market).map(([k, v]) => [k, Object.keys(v).length])),
    { crops: 13, shop: 877, consignments: 895 })
  assert.equal(directory.filter(x => x.icon).length, 1783)
  assert.deepEqual(market, json('offline/data/market.json'))
})

test('所有展示位图原尺寸 WebP，图鉴与市场共用内容哈希，离线目录没有未引用图片', () => {
  const manifest = json('offline/data/icons.json')
  const paths = new Set([...rows, ...directory].map(x => x.icon).filter(Boolean))
  for (const path of paths) assert.match(path, /^\/icons\/[a-f0-9]{64}\.webp$/)
  for (const name of ['brand-wordmark-v3-280', 'hyg-favicon-48', 'coin', 'official-cursor-1']) paths.add(`/brand/${name}.webp`)
  assert.deepEqual(paths, new Set(Object.keys(manifest)))
  const hashes = new Set()
  for (const path of paths) {
    const bytes = read(`.catalog/public${path}`)
    assert.deepEqual(dimensions(bytes), manifest[path], path)
    const digest = hash(bytes)
    if (path.startsWith('/icons/')) assert.equal(path, `/icons/${digest}.webp`)
    assert.ok(!hashes.has(digest), `未去重的图片 ${path}`)
    hashes.add(digest)
  }
  const expected = new Set([...paths, '/brand/paper-texture-0.svg', '/brand/paper-texture-1.svg'])
  for (const root of ['offline', '.catalog']) {
    const files = readdirSync(new URL(`../${root}/public/`, import.meta.url), { recursive: true, withFileTypes: true })
    assert.deepEqual(new Set(files.filter(f => f.isFile()).map(f => `/${f.parentPath.split(/[\\/]/).at(-1)}/${f.name}`)), expected)
  }
})

test('展示图转码不改变图鉴及菜肴识别模板', () => {
  assert.equal(hash(read('src/capture-templates.bin')), 'f0038c6f1e66b78ab5c54106435ca06bd8786d6b7715a8af0fa50c3630d52971')
  assert.equal(hash(read('src/proficiency.bin')), 'eecdf055bcbcafd7422a93d301c3ad79e28dc41be5f14bd401f6ab6c0a3e19b8')
})
