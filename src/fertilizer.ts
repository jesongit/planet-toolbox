export type Reminder = { deadline: number | null; recent: number[] }
export const reminderKey = 'xingjian.toolbox.fertilizer.v1'
const valid = (minutes: number) => Number.isInteger(minutes) && minutes > 0 && minutes < 6000

export function readReminder(raw: string | null): Reminder {
  if (raw === null) return { deadline: null, recent: [] }
  const { deadline, recent } = JSON.parse(raw)
  if (!(deadline === null || (Number.isSafeInteger(deadline) && deadline > 0 && deadline <= 8.64e15)) ||
      !Array.isArray(recent) || recent.length > 4 || !recent.every(valid)) throw Error('提醒记录无效')
  return { deadline, recent }
}

export function startReminder(recent: number[], minutes: number, now = Date.now()): Reminder {
  if (!valid(minutes)) throw Error('请设置 1 分钟到 99 小时 59 分钟之间的时长')
  return { deadline: now + minutes * 60000, recent: [minutes, ...recent.filter(n => n !== minutes)].slice(0, 4) }
}

export const digits = (n: number) => String(n).padStart(2, '0')
export const duration = (minutes: number) => `${digits(Math.floor(minutes / 60))}:${digits(minutes % 60)}`
