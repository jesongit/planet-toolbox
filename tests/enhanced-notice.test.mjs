import test from 'node:test'
import assert from 'node:assert/strict'
import { enhancedNotices } from '../src/enhanced-notice.ts'

const home = { visiting:false, profile:{ uid:'10000001', nick:'自己', starCode:'TEST0001' } }
const visit = { visiting:true, profile:{ uid:'10000002', nick:'小星' } }
function setup() {
  const messages = [], actions = []
  const log = code => actions.push(code)
  const notices = enhancedNotices(async args => { messages.push(args); return 'accepted' })
  const finish = (overrides = {}) => notices.finish(log, {
    world:home, manual:false, confirmed:[], failures:[], missing:[], ...overrides,
  })
  return { messages, actions, log, notices, finish }
}

test('首次、换岛、回家和主动检查有反馈，静默轮询去重，浮窗不含 UID 或星空码', () => {
  const { notices, finish, messages, actions } = setup()
  finish()
  finish()
  finish({manual:true})
  finish({world:visit})
  finish({world:visit})
  finish()
  assert.equal(messages.length,4)
  assert.match(messages[2].message,/拜访 小星/)
  assert.match(messages[3].message,/本岛/)
  assert.equal(actions.filter(a=>a==='enhanced_notice_world').length,3)
  assert.doesNotMatch(JSON.stringify(messages),/1000000|TEST0001/)
  notices.reset()
  finish()
  assert.equal(messages.length,5)
})

test('只有常驻商品时说明跳过原因，不重复提示或虚报商品上传成功', () => {
  const {finish,messages} = setup()
  finish({onlyCommon:true})
  finish({onlyCommon:true})
  assert.equal(messages.length,1)
  assert.match(messages[0].message,/无新增上传\n格连商店仅有常驻商品，已跳过/)
  finish({onlyCommon:true,confirmed:[{channel:'crops',body:{entries:[{}]}}]})
  assert.match(messages[1].message,/上传已确认\n菜价 1\n格连商店仅有常驻商品，已跳过/)
})

test('发布进度和确认分开，分批累计，仅统计确认项，同时展示部分失败', () => {
  const { notices, finish, log, messages } = setup()
  notices.startUpload(log,visit,false)
  assert.equal(messages[0].progress,true)
  assert.match(messages[0].message,/通过 Bot 上传/)
  assert.doesNotMatch(messages[0].message,/已确认/)
  finish({world:visit, confirmed:[
    {channel:'shop',body:{items:[{},{}]}},{channel:'shop',body:{items:[{}]}},
    {channel:'crops',body:{entries:[{},{}]}},{channel:'consignments',body:{entries:[{}]}},{channel:'sold',body:{}},
  ], failures:['请求超时，请核对市场']})
  assert.equal(messages[1].progress,false)
  assert.match(messages[1].message,/部分已确认\n菜价 2 · 商品 3 · 寄售 1 · 已售 1/)
  assert.match(messages[1].message,/请求超时/)
  assert.doesNotMatch(messages[1].message,/补填|体长/)
})

test('同一失败不刷屏，手动检查、恢复和缺项分别反馈，失败不报成功', () => {
  const { notices, finish, log, messages } = setup()
  notices.failed(log,'读取不完整',false)
  notices.failed(log,'读取不完整',false)
  assert.equal(messages.length,1)
  notices.failed(log,'读取不完整',true)
  finish()
  assert.match(messages.at(-1).message,/已恢复检查/)
  finish({missing:['寄售架未读到']})
  finish({missing:['寄售架未读到']})
  assert.equal(messages.length,4)
  assert.match(messages.at(-1).message,/寄售架未读到/)
  const failures = ['商品 · 未确认发布结果，请核对市场']
  finish({failures})
  notices.startUpload(log,home,false)
  finish({failures})
  assert.equal(messages.length,5)
  assert.doesNotMatch(messages.at(-1).message,/上传已确认|已上架/)
})

test('明细保存结果单列，不改变上传结论，重复异常不刷屏', () => {
  const { finish, messages } = setup()
  const historyIssue = '本次上传记录未保存'
  finish({confirmed:[{channel:'shop',body:{items:[{}]}}],historyIssue})
  assert.match(messages.at(-1).message,/上传已确认\n商品 1\n本次上传记录未保存/)
  finish()
  assert.equal(messages.length,1)
  const failure = {failures:['请求超时，请核对市场'],historyIssue}
  finish(failure)
  finish(failure)
  assert.equal(messages.length,2)
  assert.match(messages.at(-1).message,/未完整确认\n请求超时，请核对市场\n本次上传记录未保存/)
})

test('原生提示暂缓、失败和 IPC 不可用均不影响操作，日志仅带固定原因', async () => {
  const actions = []
  for (const result of ['deferred','failed','error']) {
    const notices=enhancedNotices(async () => { if (result==='error') throw Error('private'); return result })
    notices.show(code=>actions.push(code),'sync','不进入日志的对话框内容')
  }
  await new Promise(resolve=>setImmediate(resolve))
  assert.equal(actions.filter(a=>a==='enhanced_notice_deferred').length,1)
  assert.equal(actions.filter(a=>a==='enhanced_notice_failed').length,2)
  assert.ok(actions.every(code=>/^enhanced_notice_[a-z]+$/.test(code)))
})
