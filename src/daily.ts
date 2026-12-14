import { shopPeriod } from '../offline/functions/period.ts'

export const dailyKey = 'xingjian.toolbox.daily.v1'
export const dailyPeriod = shopPeriod
const quiz = '万象馆知识问答'
export const presets = [
  '推进主线', '提升厨艺', '星锚购买', '砍伐树木', '采集矿石', '清理杂草',
  '挖掘土坑', '收集流星', '友邻好感', '接星订单', '收获作物', '作物浇水',
  '采集花朵', '花朵浇水', '每日足迹', '街市每日', '西薇抽奖', '购买种子', quiz,
]
const defaults = ['提升厨艺', '星锚购买', '友邻好感', '接星订单', '每日足迹', '街市每日', quiz]
export type Daily = { version: 2; period: string; custom: string[]; visible: string[]; done: string[]; order: string[]; removedPresets?: string[] }
export function dailyTasks(state: Daily) {
  return state.order.filter(name => !state.removedPresets?.includes(name))
}
// 移到目标行的位置。隐藏和删除的预设保留在顺序中，恢复时仍在原处。
export function moveDaily(state: Daily, task: string, target: string): Daily {
  const tasks = dailyTasks(state)
  if (task === target || !tasks.includes(task) || !tasks.includes(target)) return state
  const order = [...state.order]
  const index = order.indexOf(target)
  order.splice(order.indexOf(task), 1)
  order.splice(index, 0, task)
  return { ...state, order }
}
export function readDaily(raw: string | null, now = Date.now()): Daily {
  const { period } = dailyPeriod(now)
  if (raw === null) return { version: 2, period, custom: [], visible: [...defaults], done: [], order: [...presets] }
  const saved = JSON.parse(raw)
  const removedPresets: string[] = saved.removedPresets === undefined ? [] : saved.removedPresets
  const savedOrder: string[] = saved.order === undefined ? [] : saved.order
  for (const list of [saved.custom, saved.visible, saved.done, removedPresets, savedOrder]) {
    if (!Array.isArray(list) || list.some(x => typeof x !== 'string' || !x.trim())) throw Error('每日记录格式异常')
  }
  const done: string[] = saved.period === period ? saved.done : []
  const custom: string[] = saved.custom.filter((name: string) => !presets.includes(name))
  const known = new Set<string>([...saved.custom, ...presets])
  const order = [...new Set([...savedOrder.filter(name => known.has(name)), ...known])]
  if (saved.version === 2) {
    // 旧版没有顺序字段。同名自定义任务转为预设，保留原位置、显隐和进度。
    const visible = saved.order === undefined && !saved.custom.includes(quiz) && !saved.visible.includes(quiz)
      ? [...saved.visible, quiz] : saved.visible
    const state: Daily = { version: 2, period, custom, visible, done, order }
    if (!removedPresets.length) return state
    // 旧客户端可能仍在显隐或完成列表里保留已删除的预设。
    const keep = (name: string) => !removedPresets.includes(name) || !presets.includes(name)
    return { ...state, removedPresets, visible: state.visible.filter(keep), done: done.filter(keep) }
  }
  if (saved.version !== undefined) throw Error('每日记录版本不兼容')
  // 旧版使用任务名作为键。自定义任务若成为预设，沿用原来的显隐和完成状态。
  const visible = [...defaults.filter(name => !saved.custom.includes(name)),
    ...saved.custom.filter((name: string) => saved.visible.includes(name))]
  return { version: 2, period, custom, visible, order, done: done.filter(name => known.has(name)) }
}
export function toggleDaily(state: Daily, task: string, editing: boolean): Daily {
  const field = editing ? 'visible' : 'done'
  const values = state[field]
  return { ...state, [field]: values.includes(task) ? values.filter(x => x !== task) : [...values, task] }
}
export function removeDaily(state: Daily, task: string): Daily {
  if (!dailyTasks(state).includes(task)) return state
  const keep = (name: string) => name !== task
  const next = { ...state, custom: state.custom.filter(keep), visible: state.visible.filter(keep), done: state.done.filter(keep) }
  if (presets.includes(task)) next.removedPresets = [...(state.removedPresets ?? []), task]
  else next.order = state.order.filter(keep)
  return next
}
export function addDaily(state: Daily, input: string): Daily {
  const name = input.trim()
  if (!name || name.length > 40) throw Error('请输入 1 至 40 个字符')
  if (dailyTasks(state).includes(name)) throw Error('任务已存在，可在齿轮中勾选')
  if (presets.includes(name)) {
    const next = { ...state, visible: [...state.visible, name] }
    next.removedPresets = state.removedPresets?.filter(task => task !== name)
    if (!next.removedPresets?.length) delete next.removedPresets
    return next
  }
  const order = [...state.order]
  const firstPreset = order.findIndex(task => presets.includes(task))
  order.splice(firstPreset < 0 ? order.length : firstPreset, 0, name)
  return { ...state, order, custom: [...state.custom, name], visible: [...state.visible, name] }
}
