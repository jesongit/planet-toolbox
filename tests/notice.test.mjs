import test from 'node:test'
import assert from 'node:assert/strict'
import { createNotice } from '../src/notice.ts'

test('桌面通知只调用一次对应原生接口，图鉴沿用专用请求', async () => {
  const sent = [], local = []
  const notify = createNotice(async (channel, args) => {
    sent.push([channel, args.message])
    if (channel === 'toolbox_notice') return true
  }, text => local.push(text))
  await notify('已复制')
  await notify('已录入', 'codex_notice')
  await notify('')
  assert.deepEqual(sent, [['toolbox_notice', '已复制'], ['codex_notice', '已录入']])
  assert.ok(!local.some(Boolean))
})

test('网页、原生拒绝和 IPC 异常均在本地提示，不二次提交', async () => {
  const local = []
  let calls = 0
  for (const send of [undefined, async () => { calls++; return false }, async () => { calls++; throw Error() }]) {
    const notify = createNotice(send, text => { if (text) local.push(text) })
    await notify('提示')
  }
  assert.equal(calls, 2)
  assert.deepEqual(local, ['提示', '提示', '提示'])
})

test('通知已被清空或替换后，较早的 IPC 异常不会重新显示', async () => {
  for (const replacement of ['', '新消息']) {
    const local = []
    let reject
    const notify = createNotice(async (_, { message }) => message === '旧消息'
      ? new Promise((_, fail) => { reject = fail }) : true, text => local.push(text))
    const pending = notify('旧消息')
    await notify(replacement)
    reject(Error())
    await pending
    assert.ok(!local.some(Boolean))
  }
})
