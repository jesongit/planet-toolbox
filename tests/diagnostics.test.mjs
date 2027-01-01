import assert from 'node:assert/strict'
import test from 'node:test'
import { useDiagnostics } from '../src/diagnostics.ts'
import { describeEnvironment } from '../src/environment-diagnosis.ts'

const off = { enabled: false, cpu: null, memory: null, error: '' }
const on = { ...off, enabled: true }
const empty = { windows:null, elevated:null, build:null, gameVersion:null, state:'no_sample', failure:null }
const denied = {
  windows:[10,0,26100], elevated:true, build:'123456abcdef', gameVersion:[1,2,3,4], state:'failed',
  failure:{ step:'module_snapshot', win32:5, consecutive:7, unixMs:1800000000000, cause:'access_denied' },
}

test('环境诊断按本次运行的样本下结论，无样本不报正常，已恢复或停用不再误报失败', () => {
  const result = describeEnvironment(empty)
  assert.equal(result.title, '本次运行暂无游戏访问样本')
  assert.match(result.detail, /无法判断/)
  assert.ok(result.rows.every(([,value]) => value === '未获取'))
  for (const [state, title] of [['recovered','最近一次游戏访问正常'], ['disabled','增强辅助已关闭']]) {
    const snapshot = describeEnvironment({...denied, state})
    assert.equal(snapshot.title, title)
    assert.equal(snapshot.failed, false)
    assert.equal(snapshot.code + snapshot.evidence + snapshot.detail, '')
  }
  assert.match(describeEnvironment({...empty,state:'failed'}).title, /失败/)
})

test('模块列表被拒绝可区分已打开的游戏进程，不推断拦截来源或把权限状态当作原因', () => {
  for (const elevated of [true, false, null]) {
    const result = describeEnvironment({...denied,elevated})
    assert.equal(result.title, '获取模块列表失败')
    assert.equal(result.code, 'Win32 5')
    assert.match(result.evidence, /最近失败 .*连续失败 7 次/)
    assert.match(result.detail, /已打开游戏进程，系统拒绝获取模块列表/)
    assert.match(result.detail, /无法确定拦截来源.*同一时间.*系统.*安全软件/)
    assert.doesNotMatch(result.detail, /提权|管理员|关闭|禁用/)
    assert.deepEqual(result.rows.map(([,value]) => value), ['10.0.26100',
      elevated == null ? '未获取' : elevated ? '已提权' : '未提权', denied.build, '1.2.3.4'])
  }
  const open = describeEnvironment({...denied, failure:{...denied.failure, step:'open_process'}})
  assert.equal(open.title, '打开游戏进程失败')
  assert.doesNotMatch(open.detail, /已打开游戏进程/)
  const length = describeEnvironment({...denied, failure:{...denied.failure, cause:'snapshot_length', win32:24}})
  assert.equal(length.code, 'Win32 24')
  assert.match(length.detail, /快照长度不符/)
  assert.doesNotMatch(length.detail, /拒绝|拦截|变化/)
  const image = describeEnvironment({...denied, failure:{...denied.failure, step:'image_mismatch', cause:'image_mismatch', win32:null}})
  assert.equal(image.code, '无系统错误码')
  assert.match(image.detail, /程序名称/)
  for (const [step, expected] of [['game_missing', /没有找到游戏/], ['multiple_games', /多个游戏/],
    ['game_loading', /加载/], ['game_layout', /版本/], ['world_pending', /场景/],
    ['player_pending', /登录玩家/], ['read_incomplete', /不完整/]]) {
    const result = describeEnvironment({...denied, failure:{...denied.failure, step, cause:step, win32:null}})
    assert.equal(result.code, '无系统错误码')
    assert.match(result.detail, expected)
    assert.doesNotMatch(result.detail, /拒绝|拦截/)
  }
})

test('环境诊断手动触发，等待中不重入，原生错误不回显，不影响目录和调试开关', async t => {
  t.mock.timers.enable({ apis:['setTimeout'] })
  const first = Promise.withResolvers(), notices = []
  let calls = 0
  const ui = useDiagnostics(async (command, ...args) => {
    if (command === 'diagnostics_status') return off
    if (command === 'diagnostics_set') return on
    if (command === 'diagnostics_open') return
    if (command === 'enhanced_notice') { notices.push(args[0]); return 'deferred' }
    assert.equal(command, 'diagnostics_environment')
    assert.deepEqual(args, [])
    if (++calls === 1) return first.promise
    if (calls === 2) throw '私有路径'
    return empty
  })
  await ui.diagnose()
  await ui.setActive(true)
  assert.equal(calls, 0)
  const pending = ui.diagnose()
  await ui.diagnose()
  assert.equal(ui.diagnosing.value, true)
  assert.equal(calls, 1)
  assert.deepEqual(notices, [{feature:'diagnostics', message:'正在诊断运行环境', progress:true}])
  await ui.open()
  await ui.toggle()
  assert.equal(ui.folderMessage.value, '已请求系统打开日志目录')
  assert.equal(ui.status.value.enabled, true)
  first.resolve(denied)
  await pending
  await ui.diagnose({ detail:2 })
  assert.equal(calls, 1)
  assert.equal(ui.diagnosing.value, false)
  assert.deepEqual(notices.at(-1), {feature:'diagnostics',message:'环境诊断 · 获取模块列表失败 · Win32 5',progress:false})
  assert.equal(ui.environment.value.failed, true)
  await ui.diagnose()
  assert.equal(ui.environment.value, undefined)
  assert.equal(ui.environmentError.value, '环境诊断失败，请重试')
  assert.equal(notices.at(-1).message, ui.environmentError.value)
  await ui.diagnose()
  assert.equal(calls, 3)
  assert.equal(ui.environmentError.value, '')
  assert.match(notices.at(-1).message, /暂无游戏访问样本/)
  assert.doesNotMatch(JSON.stringify(notices), /私有路径|123456abcdef/)
  ui.setActive(false)
  assert.equal(ui.environment.value, undefined)
})

test('调试开关默认关闭，进入设置只读原生状态，关闭后仍可打开目录', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const calls = []
  const ui = useDiagnostics(async (...args) => {
    calls.push(args)
    return args[1]?.enabled ? on : off
  })
  assert.deepEqual(ui.status.value, off)
  await ui.toggle()
  await ui.open()
  await ui.refresh()
  assert.deepEqual(calls, [])
  await ui.setActive(true)
  t.mock.timers.tick(15000)
  await ui.toggle()
  assert.deepEqual(ui.status.value, on)
  await ui.toggle()
  t.mock.timers.tick(15000)
  await ui.open({ detail:1 })
  await ui.open({ detail:2 })
  assert.deepEqual(calls, [
    ['diagnostics_status'], ['diagnostics_set', { enabled: true }],
    ['diagnostics_set', { enabled: false }],
    ['enhanced_notice', { feature:'diagnostics', message:'正在打开日志目录', progress:true }],
    ['diagnostics_open'],
    ['enhanced_notice', { feature:'diagnostics', message:'已请求系统打开日志目录', progress:false }],
  ])
  assert.equal(ui.folderMessage.value, '已请求系统打开日志目录')
})

test('调试状态尚未读到或读取失败时可独立打开日志，避免重复启动，失败后可重试', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const status = Promise.withResolvers(), first = Promise.withResolvers()
  const notices = []
  let opens = 0
  const ui = useDiagnostics(async (command, args) => {
    if (command === 'diagnostics_status') return status.promise
    if (command === 'enhanced_notice') {
      notices.push(args)
      if (args.progress) return 'deferred'
      throw Error('通知暂不可用')
    }
    assert.equal(command, 'diagnostics_open')
    return ++opens === 1 ? first.promise : undefined
  })
  const load = ui.setActive(true)
  const opening = ui.open()
  assert.equal(ui.ready.value, false)
  assert.equal(ui.opening.value, true)
  await ui.open()
  assert.equal(opens, 1)
  assert.equal(notices.length, 1)
  assert.equal(ui.folderMessage.value, '')
  status.reject(Error('unavailable'))
  await load
  first.reject('不应显示的系统路径')
  await opening
  assert.equal(ui.opening.value, false)
  assert.equal(ui.folderFailed.value, true)
  assert.equal(ui.folderMessage.value, '无法打开日志目录，请重试')
  assert.deepEqual(notices[1], {feature:'diagnostics', message:ui.folderMessage.value, progress:false})
  await ui.open()
  assert.equal(opens, 2)
  assert.equal(ui.ready.value, false)
  assert.ok(ui.readError.value)
  assert.equal(ui.folderFailed.value, false)
  assert.equal(ui.folderMessage.value, '已请求系统打开日志目录')
  assert.equal(notices.length, 4)
  assert.doesNotMatch(JSON.stringify(notices), /系统路径/)
  ui.setActive(false)
  assert.equal(ui.folderMessage.value, '')
})

test('原生已启用时每五秒读取，慢查询不重叠，关闭后旧查询不能恢复轮询', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const slow = Promise.withResolvers()
  let count = 0
  const ui = useDiagnostics(async command => {
    if (command === 'diagnostics_set') return off
    return ++count === 1 ? on : slow.promise
  })
  await ui.setActive(true)
  t.mock.timers.tick(4999)
  assert.equal(count, 1)
  t.mock.timers.tick(15001)
  assert.equal(count, 2)
  await ui.toggle()
  slow.resolve({ ...on, cpu: 0, memory: 32 })
  await new Promise(resolve => setImmediate(resolve))
  t.mock.timers.tick(10000)
  assert.equal(count, 2)
  assert.deepEqual(ui.status.value, off)
})

test('离开设置后停止刷新，重进时等待写入完成再读取，重复点击只发送一次', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const write = Promise.withResolvers()
  const sample = { ...on, cpu: 0, memory: 48.5, error: '写入失败' }
  let calls = 0
  const ui = useDiagnostics(async () => [off, write.promise, sample][calls++])
  await ui.setActive(true)
  const pending = ui.toggle()
  await ui.toggle()
  await ui.setActive(false)
  await ui.setActive(true)
  assert.equal(calls, 2)
  write.resolve(on)
  await pending
  assert.deepEqual(ui.status.value, sample)
  await ui.setActive(false)
  t.mock.timers.tick(30000)
  assert.equal(calls, 3)
})

test('采样停止但持久化标记清除失败时，允许再次主动关闭', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const retained = { ...on, error: '采样已停止，请重试关闭' }
  const calls = []
  const ui = useDiagnostics(async (command, args) => {
    if (command === 'diagnostics_status') return retained
    calls.push(args)
    return calls.length === 1 ? retained : off
  })
  await ui.setActive(true)
  await ui.toggle()
  assert.deepEqual(ui.status.value, retained)
  await ui.toggle()
  assert.deepEqual(calls, [{ enabled: false }, { enabled: false }])
  assert.deepEqual(ui.status.value, off)
})

test('首次读取失败后自动重试，离开设置取消重试，恢复关闭状态后不再轮询', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  let calls = 0
  const ui = useDiagnostics(async () => {
    if (++calls < 3) throw new Error('unavailable')
    return off
  })
  await ui.setActive(true)
  await ui.setActive(false)
  t.mock.timers.tick(5000)
  assert.equal(calls, 1)
  await ui.setActive(true)
  assert.ok(ui.readError.value)
  t.mock.timers.tick(5000)
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(ui.ready.value, true)
  assert.equal(ui.readError.value, '')
  t.mock.timers.tick(10000)
  assert.equal(calls, 3)
})

test('运行日志写入失败时保持 Debug 关闭，自动复查至恢复', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  let reads = 0
  const ui = useDiagnostics(async command => {
    assert.equal(command, 'diagnostics_status')
    return ++reads === 1 ? { ...off, error: '运行日志写入失败' } : off
  })
  await ui.setActive(true)
  assert.equal(ui.status.value.enabled, false)
  assert.equal(ui.status.value.error, '运行日志写入失败')
  t.mock.timers.tick(5000)
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(ui.status.value, off)
  t.mock.timers.tick(10000)
  assert.equal(reads, 2)
})

test('接口失败时禁用并可重试，切换失败重新核对原生状态，目录错误独立反馈', async () => {
  let calls = 0
  const ui = useDiagnostics(async command => {
    if (!calls++) throw new Error('unavailable')
    if (command === 'diagnostics_set') throw '保存失败'
    if (command === 'diagnostics_open') throw '打开失败'
    return off
  })
  await ui.setActive(true)
  assert.equal(ui.ready.value, false)
  assert.ok(ui.readError.value)
  await ui.toggle()
  assert.equal(calls, 1)
  await ui.refresh()
  assert.equal(ui.readError.value, '')
  await ui.toggle()
  assert.equal(calls, 4)
  assert.equal(ui.actionError.value, '保存失败')
  assert.deepEqual(ui.status.value, off)
  await ui.open()
  assert.equal(ui.actionError.value, '保存失败')
  assert.equal(ui.folderMessage.value, '无法打开日志目录，请重试')
})

const access = {
  imageIndex:2, readThisRun:true, readThisImage:false, snapshotOk:false, snapshotUs:36,
  firstFailureMs:1800000000000, sinceSeenMs:0, sinceStartMs:null,
}
const sample = { ...denied, arch:'x86_64', access }
const inspection = (report, unix_ms=1800000000000) => JSON.stringify({
  stage:'environment', event:'complete', reason:'environment_checked', unix_ms, report,
})

test('环境诊断区分快照与实际读取，缺少启动时间时保留未知', () => {
  const rows = Object.fromEntries(describeEnvironment(sample).rows)
  assert.equal(rows['工具箱架构'], 'x64')
  assert.equal(rows['本次运行有成功读取'], '是')
  assert.equal(rows['当前进程有成功读取'], '否')
  assert.equal(rows['已核实的进程切换'], '1 次')
  assert.equal(rows['最近模块快照'], '失败')
  assert.equal(rows['快照耗时'], '36 微秒')
  assert.equal(rows['距首次核实'], '0 毫秒')
  assert.equal(rows['距游戏启动'], '未获取')
})

test('对照仅选最新完整诊断，忽略截断行、私有值和没有结果的日志', async () => {
  const {compareReports} = await import('../src/environment-diagnosis.ts')
  const remote = {...sample, arch:'PRIVATE', build:'private-path', windows:[10,0,22000], state:'recovered', failure:null,
    access:{...access,readThisImage:true,snapshotOk:true,snapshotUs:522}}
  const here = describeEnvironment(sample)
  const comparison = compareReports(here, [
    inspection(remote) + '\n{"report":', inspection(sample, 1788888888888),
  ])
  assert.deepEqual(comparison.differences.find(([k])=>k==='Windows 版本'),['Windows 版本','10.0.26100','10.0.22000'])
  assert.deepEqual(comparison.differences.find(([k])=>k==='最近模块快照'),['最近模块快照','失败','成功'])
  assert.ok(comparison.unknown.includes('工具箱架构'))
  assert.doesNotMatch(JSON.stringify(comparison),/private/i)
  assert.throws(()=>compareReports(here,['{}']))
})

test('日志对照处理取消、超限、超时和离开页面后的迟到结果，浮窗不包含文件信息',async t=>{
  t.mock.timers.enable({apis:['setTimeout']})
  const notices=[]
  const ui=useDiagnostics(async (cmd,args)=>{
    if(cmd==='diagnostics_status')return off
    if(cmd==='diagnostics_environment')return sample
    if(cmd==='enhanced_notice')notices.push(args)
  })
  await ui.setActive(true)
  await ui.diagnose()
  await ui.compare([])
  assert.match(notices.at(-1).message,/取消/)
  const valid=new File([inspection(sample)],'private.jsonl')
  await ui.compare([valid])
  assert.equal(ui.comparison.value.differences.length,0)
  await ui.compare([valid,valid,valid])
  assert.equal(ui.comparison.value,undefined)
  assert.match(ui.compareError.value,/最多/)
  await ui.compare([{size:262145,text(){throw Error('private')}}])
  assert.match(ui.compareError.value,/最多/)
  const deferred=Promise.withResolvers()
  const pending=ui.compare([{size:1,text:()=>deferred.promise}])
  t.mock.timers.tick(10001)
  await pending
  assert.match(ui.compareError.value,/超时/)
  const stale=ui.compare([{size:1,text:()=>deferred.promise}])
  ui.setActive(false)
  deferred.resolve(inspection(sample))
  await stale
  assert.equal(ui.comparison.value,undefined)
  assert.equal(ui.comparing.value,false)
  assert.doesNotMatch(JSON.stringify(notices),/private/i)
})
