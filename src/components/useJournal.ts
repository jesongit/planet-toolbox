import { ref, shallowRef } from 'vue'
import { addCreatures, creatureIsland, creatureNames, readToday, type TodayCreatures } from '../today-creatures.ts'
import { displayKey, journalKey, journalMax, normalizeFurnitureMarks, ratingBadge, type Item } from '../catalog-core.ts'
import { dailyRecord, openRecord, RecordCancelled, reminderRecord, trackRecordTask } from '../records.ts'
import { readDaily } from '../daily.ts'
import { readReminder } from '../fertilizer.ts'
import { journalTrace, type ResetRequest } from '../journal-actions.ts'
import type { SyncPreview } from '../enhanced-sync.ts'
import { readGameRecord, type GameRecord } from '../collection-extras.ts'
import { readLocalProfile, saveProfile } from '../shop-publish.ts'

export type Marks = Record<string, number>
const storageKey = 'xingjian.toolbox.journal.v1'

interface Journal {
  marks: Marks
  fixed: string[]
  recent: string[]
  todayCreatures?: TodayCreatures
  gameRecord?: GameRecord
}

function keys(value: unknown): string[] {
  if (!Array.isArray(value) || value.some(key => typeof key !== 'string')) throw Error()
  return [...new Set<string>(value.map(displayKey))]
}

export function readJournal(raw: string | null): Journal {
  if (raw === null) return { marks: {}, fixed: [], recent: [] }
  const { marks, fixed, recent, todayCreatures, gameRecord } = JSON.parse(raw)
  if (!marks || typeof marks !== 'object' || Array.isArray(marks)) throw Error()
  for (const [key, value] of Object.entries(marks)) {
    const max = journalMax(journalKey(key)) ?? 4
    // Older creature catalogues cap the three visible stars at 3. Radiance is stored as 4.
    const limit = key.startsWith('creatures:') && max === 3 ? 4 : max
    if (typeof value !== 'number' || !Number.isInteger(value) || value < 0 || value > limit) throw Error()
  }
  const today = readToday(todayCreatures)
  return { marks: normalizeFurnitureMarks(marks), fixed: keys(fixed), recent: keys(recent),
    ...(today && { todayCreatures: today }), ...(gameRecord !== undefined && { gameRecord: readGameRecord(gameRecord) }) }
}

export function useJournal(notify: (message: string) => void) {
  const warning = ref('')
  const marks = shallowRef<Marks>({})
  const gameRecord = shallowRef<GameRecord>()
  const fixed = shallowRef<string[]>([])
  const recent = shallowRef<string[]>([])
  const resetting = ref(false)
  const store = openRecord('journal', storageKey, readJournal)
  const publish = creatureIsland()
  let loaded = false
  const initialized = store.ready.then(ok => {
    if (!ok) {
      publish()
      warning.value = '手账读取失败，已暂停写入。请检查本机数据和权限后重新打开。'
      return false
    }
    const data = store.read()
    marks.value = data.marks
    gameRecord.value = data.gameRecord
    fixed.value = data.fixed
    recent.value = data.recent
    loaded = true
    publish(data.todayCreatures)
    return true
  })
  const ready = Promise.all([initialized, dailyRecord.ready, reminderRecord.ready]).then(results => results.every(Boolean))

  async function persist(change: (current: Journal) => Partial<Journal>, canCommit?: () => boolean | Promise<boolean>) {
    if (resetting.value) return false
    let changes: Partial<Journal> = {}
    try {
      const next = await store.update(current => {
        changes = change(current)
        return { ...current, ...changes }
      }, canCommit)
      if (changes.marks) marks.value = next.marks
      if (changes.fixed) fixed.value = next.fixed
      if (changes.recent) recent.value = next.recent
      if (changes.todayCreatures) publish(next.todayCreatures)
      warning.value = ''
      return true
    } catch (error) {
      if (error instanceof RecordCancelled) return false
      if (loaded) {
        notify('')
        warning.value = '手账保存失败，请检查记录是否变化、存储空间和权限后重试。'
      }
      return false
    }
  }

  function withRecent(item: Item, previous: string[]) {
    return [item.key, ...previous.filter(key => key !== item.key)].slice(0, 50)
  }

  function remember(item: Item) {
    return persist(current => ({ recent: withRecent(item, current.recent) }))
  }

  async function toggleFixed(item: Item) {
    const keys = (item.parts ?? [item]).map(part => part.key)
    let remove = false
    if (await persist(({ fixed }) => {
      remove = keys.some(key => fixed.includes(key))
      return { fixed: remove ? fixed.filter(key => !keys.includes(key)) : [...keys, ...fixed] }
    })) notify(remove ? '已取消固定' : '已加入固定清单')
  }

  async function record(item: Item, value: number, source?: 'badge') {
    const previous = marks.value[item.key]
    const log = source === 'badge' ? journalTrace() : undefined
    if (source === 'badge') {
      log?.(item.kind === 'creatures' ? 'badge_max' : 'badge_perfect')
      if (ratingBadge(item, previous)?.next !== value) {
        log?.('badge_stale')
        return false
      }
    } else if (value === 4 && (item.kind === 'creatures' || item.kind === 'cooking')) return false
    let stale = false
    const saved = await persist(({ marks, recent }) => {
      // 仅处理点击时看到的徽章状态，避免排队中的重复点击覆盖刚保存的进度。
      if ((source === 'badge' && marks[item.key] !== previous) ||
          ((item.kind === 'creatures' || item.kind === 'cooking') && marks[item.key] === 4 && previous !== 4 && value !== 4)) {
        stale = true
        throw new RecordCancelled()
      }
      if (value) marks[item.key] = value
      else delete marks[item.key]
      return { marks, recent: withRecent(item, recent) }
    })
    log?.(saved ? 'badge_saved' : stale ? 'badge_stale' : 'badge_unsaved')
    if (!saved) return false
    if (!item.targets) {
      const label = item.kind === 'creatures' && value === 4 ? '焕彩' : `${value} 星`
      notify(`${item.name} · ${value ? item.max === 1 ? '已标记' : label : '已清除'}`)
    }
    return true
  }

  async function restore(next: Marks, silent = false, canCommit?: () => boolean | Promise<boolean>, source?: 'manual-capture' | 'uid-sync' | 'auto-unlock' | { radiantKey: string }, cleared: readonly string[] = []): Promise<boolean> {
    if (!loaded) return false
    const base = marks.value
    const snapshot = { ...next }
    // 自动录入只允许双帧确认的「焕彩个体」对应键新增焕彩。
    const radiantKey = typeof source === 'object' ? source.radiantKey : undefined
    for (const [key, value] of Object.entries(base)) {
      // 只有手动图鉴明确识别为未解锁的条目允许清除，缺项和低星仍保护焕彩。
      if (source === 'manual-capture' && cleared.includes(key) && !(key in snapshot)) continue
      if (value === 4 && key.startsWith('creatures:')) snapshot[key] = 4
    }
    if (source !== 'manual-capture' && source !== 'uid-sync' && Object.entries(snapshot).some(([key, value]) =>
      value === 4 && key.startsWith('creatures:') && base[key] !== 4 && key !== radiantKey)) return false
    // Only a confirmed right-side popup contributes to the daily count.
    const popup = source === 'auto-unlock' || radiantKey !== undefined
    const names = popup && Object.keys(snapshot).some(key => key.startsWith('creatures:') && snapshot[key] > (base[key] ?? 0))
      ? await creatureNames() : undefined
    if (!await persist(({ marks: current, todayCreatures }) => {
      // A manual edit may have completed between recognition/preview and this queued write.
      if (base !== marks.value) throw Error('手账已变化')
      const gains = names ? addCreatures(todayCreatures, current, snapshot, names) : {}
      return { marks: snapshot, ...gains }
    }, canCommit)) return false
    if (!silent) notify('已合并手账')
    return true
  }

  function prepareReset(available: (all: boolean) => boolean, syncReminder: () => Promise<void>): ResetRequest {
    const log = journalTrace()
    log('preview')
    const previewMarks = marks.value
    const journalRev = store.revision(), dailyRev = dailyRecord.revision(), reminderRev = reminderRecord.revision()
    let closed = false
    async function commit(all: boolean) {
      if (closed || resetting.value || !available(all)) {
        log('busy')
        throw Error('正在处理其他操作，请稍后重试。')
      }
      closed = true
      resetting.value = true
      log(all ? 'all' : 'atlas')
      const undo: (() => Promise<void>)[] = []
      let stage: 'daily' | 'reminder' | 'schedule' | 'journal' = 'journal'
      try {
        if (!await (all ? ready : initialized)) {
          log('unreadable')
          throw Error('本机记录读取失败，已保留原数据。')
        }
        await Promise.all([store.settled(), ...(all ? [dailyRecord.settled(), reminderRecord.settled()] : [])])
        if (!available(all) || marks.value !== previewMarks || store.revision() !== journalRev ||
            (all && (dailyRecord.revision() !== dailyRev || reminderRecord.revision() !== reminderRev))) {
          log('changed')
          throw Error('记录或窗口状态已变化，请重新核对。')
        }
        try {
          // Commit the journal last. Undo earlier writes only if still at our revision.
          if (all) {
            const daily = dailyRecord.read(), reminder = reminderRecord.read()
            stage = 'daily'
            await dailyRecord.update(() => readDaily(null), () => dailyRecord.revision() === dailyRev)
            undo.push(async () => {
              await dailyRecord.update(() => daily, () => dailyRecord.revision() === dailyRev + 1)
            })
            log(stage)
            stage = 'reminder'
            await reminderRecord.update(() => readReminder(null), () => reminderRecord.revision() === reminderRev)
            undo.push(async () => {
              await reminderRecord.update(() => reminder, () => reminderRecord.revision() === reminderRev + 1)
              await syncReminder()
            })
            log(stage)
            stage = 'schedule'
            await syncReminder()
            log(stage)
          }
          stage = 'journal'
          const next = await store.update(current => ({
            marks: {}, fixed: all ? [] : current.fixed, recent: all ? [] : current.recent,
          }), () => store.revision() === journalRev)
          marks.value = next.marks
          gameRecord.value = next.gameRecord
          fixed.value = next.fixed
          recent.value = next.recent
          publish()
          warning.value = ''
          log(stage)
          log('saved')
        } catch {
          log(`${stage}_failed`)
          const rollback = await Promise.allSettled(undo.reverse().map(revert => revert()))
          if (rollback.some(result => result.status === 'rejected')) {
            log('rollback_failed')
            throw Error('重置未完成，部分记录未能恢复。请重启后核对每日任务和肥料提醒。')
          }
          if (undo.length) log('restored')
          throw Error('重置失败，已保留原记录。请检查存储空间和权限后重试。')
        }
      } finally { resetting.value = false }
    }
    return {
      count: Object.values(previewMarks).filter(value => value > 0).length +
        Object.values(gameRecord.value?.extras.groups ?? {}).reduce((sum, ids) => sum + ids.length, 0),
      cancel() { if (!closed) { closed = true; log('cancelled') } },
      confirm: all => trackRecordTask(commit(all)),
    }
  }

  // 只在确认过的预览上精确替换。与云备份合并、截图录入分开，保留今日统计。
  async function applyGame(preview: SyncPreview, allowed: () => boolean) {
    if (!loaded || resetting.value) throw Error('手账暂不可写')
    const unchanged = () => JSON.stringify(readLocalProfile()) === JSON.stringify(preview.previous)
    const { nick, uid, starCode } = preview.profile
    const profile = { nick, starCode, uid, recognizedNick: nick, reviewed: true }
    let changed = false
    resetting.value = true
    try {
      const next = await store.update(current => {
        if (!allowed() || marks.value !== preview.marks || gameRecord.value !== preview.record || !unchanged())
          throw new RecordCancelled()
        if (preview.identity.length) {
          saveProfile(profile)
          changed = true
        }
        const extras = preview.extras.next
        return { ...current, marks: preview.next, gameRecord: Object.keys(extras).length ? { uid, extras } : undefined }
      })
      marks.value = next.marks
      gameRecord.value = next.gameRecord
      warning.value = ''
    } catch (error) {
      if (error instanceof RecordCancelled) throw Error('预览已失效，请重新同步')
      if (changed) {
        try {
          if (JSON.stringify(readLocalProfile()) !== JSON.stringify(profile)) throw Error()
          saveProfile(preview.previous)
        } catch { throw Error('同步失败，个人信息未能恢复，请核对设置') }
      }
      throw Error('同步保存失败，请核对本机记录')
    } finally {
      resetting.value = false
      if (changed) window.dispatchEvent(new Event('shop-profile'))
    }
  }
  return { ready, journalReady: initialized, marks, gameRecord, fixed, recent, warning, remember, toggleFixed, record, restore, resetting, prepareReset, applyGame }
}
