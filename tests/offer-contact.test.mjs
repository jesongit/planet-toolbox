import assert from 'node:assert/strict'
import test from 'node:test'
import { useOfferContact } from '../src/offer-contact.ts'

const code = { label: '星空码', value: 'aB01cD23' }
const uid = { label: 'UID', value: '00001234' }
function setup(overrides = {}) {
  const calls = []
  const { contactBusy, copyContact } = useOfferContact({
    copy: async text => calls.push(['copy', text]),
    remember: item => calls.push(['remember', item.key]),
    visit: async text => calls.push(['visit', text]),
    notify: text => calls.push(['notify', text]),
    local: text => calls.push(['local', text]),
    ...overrides,
  })
  return { calls, contactBusy, click: (contact, key = 'one') => copyContact({ key }, contact) }
}

test('复制回执迟到时不能把上一账号的查看历史写入新手账',async()=>{
  const copy=Promise.withResolvers()
  let account={}
  const {click,calls}=setup({copy:()=>copy.promise,account:()=>account})
  const pending=click(uid)
  account={}
  copy.resolve()
  await pending
  assert.deepEqual(calls,[['notify','已复制UID']])
})

test('等待复制成功后以原始大小写拜访，复制及拜访期间均拦截跨行重复操作', async () => {
  const copy = Promise.withResolvers()
  const visit = Promise.withResolvers()
  const { calls, click, contactBusy } = setup({
    copy: value => { calls.push(['copy', value]); return copy.promise },
    visit: value => { calls.push(['visit', value]); return visit.promise },
  })
  const pending = click(code)
  assert.equal(contactBusy.value, true)
  await click(code, 'two')
  assert.deepEqual(calls, [['copy', code.value]])
  copy.resolve()
  await click(uid, 'two')
  await click(code)
  assert.deepEqual(calls, [['copy', code.value], ['remember', 'one'], ['visit', code.value]])
  visit.resolve()
  await pending
  assert.deepEqual(calls.at(-1), ['local', '已复制星空码，已点击拜访'])
  assert.equal(contactBusy.value, false)
})

test('UID 和不符合 8 位 ASCII 字母数字要求的星空码只复制，纯字母和纯数字码可拜访', async () => {
  const { calls, click } = setup()
  for (const contact of [uid, ...['123', '123456789', '1234567_', '1234567-', '１２３４５６７８', ' abc12345', '12345678\n'].map(value => ({ label: '星空码', value }))]) {
    await click(contact)
    assert.deepEqual(calls.splice(0), [['copy', contact.value], ['remember', 'one'], ['notify', `已复制${contact.label}`]])
  }
  await click({ label: '星空码', value: '' })
  assert.deepEqual(calls, [])
  for (const value of ['01234567', 'abcdefgh']) {
    await click({ label: '星空码', value })
    assert.deepEqual(calls.at(-2), ['visit', value])
  }
})

test('复制失败不记录、不拜访，拜访失败保留复制结果及原生原因，两种失败均可重试', async () => {
  let blocked = true
  const { calls, click, contactBusy } = setup({
    copy: async () => { if (blocked) throw Error('拒绝剪贴板') },
    visit: async () => { throw '未找到游戏窗口' },
  })
  await click(code)
  assert.deepEqual(calls, [['notify', `复制失败，星空码 ${code.value}`]])
  blocked = false
  await click(code)
  assert.deepEqual(calls.slice(1), [['remember', 'one'], ['local', '已复制星空码，未找到游戏窗口']])
  assert.equal(contactBusy.value, false)
  await click(uid)
  assert.deepEqual(calls.at(-1), ['notify', '已复制UID'])
})
