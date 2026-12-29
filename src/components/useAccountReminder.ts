import { ref, watch } from 'vue'
import { readReminder, startReminder } from '../fertilizer.ts'
import { flushRecords, type AccountTools } from '../records.ts'
import { journalTrace } from '../journal-actions.ts'

type Options = {
  account(): AccountTools | undefined
  resetting(): boolean
  select(minutes: number): void
  notify(text: string): void
  schedule(deadline: number | null): Promise<void>
  listen(confirm: (deadline: number) => Promise<void>): Promise<() => void>
}

export function useAccountReminder(io: Options) {
  const state = ref(readReminder(null))
  const busy = ref(true)
  const warning = ref('')
  let generation = 0
  let tail = Promise.resolve()
  // 只有一个原生倒计时。按调用顺序撤回旧提醒，再恢复新账号的提醒。
  function schedule(deadline: number | null, current: () => boolean) {
    const task = tail.then(() => current() ? io.schedule(deadline) : undefined)
    tail = task.catch(() => {})
    return task
  }
  function fail(text: string) {
    warning.value = text
    io.notify(text)
  }
  function begin() {
    const log = journalTrace()
    log('account_reminder')
    return log
  }

  // 供重置及回滚使用。换号时不能把此前的重置结果显示在新账号上。
  async function syncReminder() {
    const account = io.account(), id = generation
    if (!account) throw Error('未选择手账')
    const current = () => id === generation && account === io.account()
    state.value = account.reminder.read()
    io.select(state.value.recent[0] ?? 30)
    await schedule(state.value.deadline, current)
    if (!current()) throw Error('手账已切换')
    warning.value = ''
  }

  watch(io.account, async (account, previous, cleanup) => {
    const id = ++generation
    const current = () => id === generation && account === io.account()
    let stop: (() => void) | undefined
    cleanup(() => { generation++; stop?.() })
    state.value = readReminder(null)
    io.select(30)
    warning.value = ''
    busy.value = true
    if (!previous && !account) return
    const log = begin()
    let reading = false
    try {
      if (previous) await schedule(null, () => true)
      else await tail
      if (!current()) return log('account_stale')
      if (!account) return log('account_unbound')
      reading = true
      await account.reminder.settled()
      if (!current()) return log('account_stale')
      const saved = account.reminder.read()
      reading = false
      // 回执只在该次订阅所属的手账生效。即使两份提醒时间相同也不能相互确认。
      const unlisten = await io.listen(async end => {
        if (io.resetting()) await flushRecords()
        if (!current() || end !== state.value.deadline) return
        await change(null, true)
      })
      if (!current()) { unlisten(); return log('account_stale') }
      stop = unlisten
      state.value = saved
      io.select(saved.recent[0] ?? 30)
      if (saved.deadline) await schedule(saved.deadline, current)
      if (!current()) return log('account_stale')
      busy.value = false
      log('account_loaded')
    } catch {
      if (!current()) return log('account_stale')
      log(reading ? 'account_read_failed' : 'account_schedule_failed')
      fail(reading ? '暂时无法读取肥料发酵提醒，已保留原记录。' : '提醒服务连接失败，请重启工具箱。')
    }
  }, { immediate: true, flush: 'sync' })

  async function change(minutes: number | null, confirmed = false) {
    const account = io.account(), id = generation
    if (!account || io.resetting() || busy.value) return
    const current = () => id === generation && account === io.account()
    const log = begin()
    const previous = state.value
    const store = account.reminder
    busy.value = true
    try {
      const draft = minutes === null ? { ...previous, deadline: null } : startReminder(previous.recent, minutes)
      const saved = await store.update(() => draft, async () =>
        current() && (confirmed || !account.verifyPlayer || await account.verifyPlayer()) && current())
      if (!current()) return log('account_stale')
      state.value = saved
      warning.value = ''
      if (!confirmed) {
        const revision = store.revision()
        try { await schedule(saved.deadline, current) }
        catch {
          if (!current()) return log('account_stale')
          log('account_schedule_failed')
          const restored = await store.update(() => previous, () => current() && store.revision() === revision)
          if (current()) {
            state.value = restored
            fail('提醒服务连接失败，已恢复之前的记录。')
          }
          return
        }
      }
      if (!current()) return log('account_stale')
      if (minutes !== null) io.select(minutes)
      log('account_saved')
    } catch {
      if (!current()) return log('account_stale')
      log('account_write_failed')
      fail(confirmed ? '无法保存确认状态，重启后可能再次提醒。' : '提醒保存失败，请检查本机数据和权限后重试。')
    } finally { if (current()) busy.value = false }
  }
  return { state, warning, busy, syncReminder, change }
}
