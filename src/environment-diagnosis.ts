export type Environment = {
  windows: [number, number, number] | null
  elevated: boolean | null
  build: string | null
  gameVersion: [number, number, number, number] | null
  state: 'no_sample' | 'failed' | 'recovered' | 'disabled'
  failure: { step:string; win32:number | null; consecutive:number; unixMs:number; cause:string } | null
}

const steps = new Map([
  ['open_query', '打开游戏进程查询信息'], ['query_path', '读取游戏路径'],
  ['process_snapshot', '获取进程列表'], ['open_process', '打开游戏进程'],
  ['module_snapshot', '获取模块列表'], ['process_times', '查询进程时间'],
  ['image_mismatch', '核对游戏程序'], ['missing_parent', '定位游戏目录'],
  ['game_missing', '查找游戏进程'], ['multiple_games', '确认唯一客户端'],
  ['game_loading', '确认游戏加载状态'], ['game_layout', '核对游戏版本'],
  ['world_pending', '核对游戏场景'], ['player_pending', '核对游戏账号'],
  ['read_incomplete', '读取游戏数据'],
])
const causes = new Map([
  ['access_denied', '系统拒绝访问。无法确定拦截来源，请查看同一时间的系统或安全软件拦截记录。'],
  ['invalid_handle', '系统报告句柄无效。请核对游戏是否已退出或重启。'],
  ['invalid_parameter', '系统报告参数无效。请核对游戏是否仍在运行，并查看同一时间的运行日志。'],
  ['partial_copy', '系统只读取了部分数据。请等游戏加载完成后再检查。'],
  ['snapshot_length', '快照长度不符。请等游戏加载完成后再检查。'],
  ['path_too_long', '未能读取完整路径。请检查游戏安装路径是否过长。'],
  ['image_mismatch', '程序名称与游戏不符。请核对正在运行的游戏客户端。'],
  ['missing_parent', '无法确定游戏程序所在目录。请核对游戏安装位置。'],
  ['game_missing', '没有找到游戏客户端。请确认游戏已启动。'],
  ['multiple_games', '检测到多个游戏客户端。请只保留一个客户端。'],
  ['game_loading', '尚未确认游戏加载完成。请进入星球后再检查。'],
  ['game_layout', '游戏数据结构与工具箱预期不一致。请核对双方版本。'],
  ['world_pending', '暂时无法确认房主与场景一致。请等切换星球完成后再检查。'],
  ['player_pending', '暂时无法确认当前登录玩家。请等登录完成后再检查。'],
  ['read_incomplete', '本次读取不完整。请查看同一时间的运行日志。'],
])

function version(parts: number[] | null, size: number) {
  return Array.isArray(parts) && parts.length === size && parts.every(n => Number.isSafeInteger(n) && n >= 0)
    ? parts.join('.') : '未获取'
}

export function describeEnvironment(data: Environment) {
  const rows = [
    ['Windows 版本', version(data.windows, 3)],
    ['工具箱权限', data.elevated === true ? '已提权' : data.elevated === false ? '未提权' : '未获取'],
    ['工具箱 SHA-256 前 12 位', typeof data.build === 'string' && /^[a-f0-9]{12}$/i.test(data.build) ? data.build : '未获取'],
    ['最近核实的游戏文件版本', version(data.gameVersion, 4)],
  ]
  const failed = data.state === 'failed'
  const failure = failed ? data.failure : null
  let title: string, detail = '', evidence = '', code = ''
  if (data.state === 'no_sample') {
    title = '本次运行暂无游戏访问样本'
    detail = '暂时无法判断。可在问题出现后再次诊断。'
  } else if (data.state === 'disabled') title = '增强辅助已关闭'
  else if (data.state === 'recovered') title = '最近一次游戏访问正常'
  else if (failed) {
    title = '最近一次游戏访问失败'
    detail = '请查看同一时间的运行日志和系统事件。'
    if (failure) {
      const { step, win32, consecutive, unixMs, cause } = failure
      title = (steps.get(step) ?? '访问游戏') + '失败'
      code = typeof win32 === 'number' && Number.isSafeInteger(win32) && win32 >= 0 ? 'Win32 ' + win32 : '无系统错误码'
      const time = Number.isSafeInteger(unixMs) && unixMs > 0 && unixMs <= 8.64e15
        ? new Date(unixMs).toLocaleString('zh-CN', { hour12:false }) : '时间未知'
      const count = Number.isSafeInteger(consecutive) && consecutive > 0 ? '连续失败 ' + consecutive + ' 次' : '次数未知'
      evidence = '最近失败 ' + time + ' · ' + count
      detail = causes.get(cause) ?? detail
      if (cause === 'access_denied' && step === 'module_snapshot')
        detail = '已打开游戏进程，系统拒绝获取模块列表。无法确定拦截来源，请查看同一时间的系统或安全软件拦截记录。'
    }
  } else throw Error('未知诊断状态')
  return { title, failed, detail, evidence, code, rows }
}
