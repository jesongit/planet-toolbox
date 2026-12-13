import { shopPeriod } from '../offline/functions/period.ts'

export const dailyKey = 'xingjian.toolbox.daily.v1'
export const dailyPeriod = shopPeriod
export const presets = [
  '推进主线', '提升厨艺', '星锚购买', '砍伐树木', '采集矿石', '清理杂草',
  '挖掘土坑', '收集流星', '友邻好感', '接星订单', '收获作物', '作物浇水',
  '采集花朵', '花朵浇水', '每日足迹', '街市每日', '西薇抽奖', '购买种子',
]
const defaults = [2, 3, 9, 10, 15, 16].map(n => presets[n - 1])
export type Daily = { version: 2; period: string; custom: string[]; visible: string[]; done: string[] }
export function readDaily(raw: string | null, now = Date.now()): Daily {
  const { period } = dailyPeriod(now)
  if (raw === null) return { version: 2, period, custom: [], visible: [...defaults], done: [] }
  const saved = JSON.parse(raw)
  for (const list of [saved.custom, saved.visible, saved.done]) {
    if (!Array.isArray(list) || list.some(x => typeof x !== 'string' || !x.trim())) throw Error('每日记录格式异常')
  }
  const done: string[] = saved.period === period ? saved.done : []
  if (saved.version === 2) return { version: 2, period, custom: saved.custom, visible: saved.visible, done }
  if (saved.version !== undefined) throw Error('每日记录版本不兼容')
  // 旧版使用任务名作为键。自定义任务若成为预设，沿用原来的显隐和完成状态。
  const custom = saved.custom.filter((name: string) => !presets.includes(name))
  const visible = [...defaults.filter(name => !saved.custom.includes(name)),
    ...saved.custom.filter((name: string) => saved.visible.includes(name))]
  return { version: 2, period, custom, visible, done: done.filter(name => presets.includes(name) || custom.includes(name)) }
}
export function toggleDaily(state: Daily, task: string, editing: boolean): Daily {
  const field = editing ? 'visible' : 'done'
  const values = state[field]
  return { ...state, [field]: values.includes(task) ? values.filter(x => x !== task) : [...values, task] }
}
export function addDaily(state: Daily, input: string): Daily {
  const name = input.trim()
  if (!name || name.length > 40) throw Error('请输入 1 至 40 个字符')
  if ([...presets, ...state.custom].includes(name)) throw Error('任务已存在，可在齿轮中勾选')
  return { ...state, custom: [...state.custom, name], visible: [...state.visible, name] }
}
