import test from 'node:test'
import assert from 'node:assert/strict'
import { contentScale } from '../src/scale.ts'
import config from '../src-tauri/tauri.conf.json' with { type: 'json' }

test('默认高度取固定宽度下缩放达到上限的首个整数', () => {
  const { width, height } = config.app.windows[0]
  assert.equal(width, 360)
  assert.equal(contentScale(width, height), contentScale(width, height * 2))
  assert.ok(contentScale(width, height - 1) < contentScale(width, height))
})

test('按比例拉伸时，文字、图标和按钮等比缩放', () => {
  for (const scale of [0.9, 1, 1.25, 1.5, 2]) {
    assert.equal(contentScale(420 * scale, 600 * scale), scale)
  }
})

test('细长窗口保留列表空间，最小窗保持可读，大窗限制放大倍数', () => {
  assert.equal(contentScale(360, 400), 0.85)
  assert.equal(contentScale(420, 1200), 420 / 380)
  assert.ok(400 / contentScale(1400, 400) >= 375)
  assert.equal(contentScale(1920, 1400), 2)
})
