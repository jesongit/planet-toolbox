import { ref, shallowRef } from 'vue'
import { addCreatures, creatureIsland, creatureNames, readToday, type TodayCreatures } from '../today-creatures.ts'
import { displayKey, journalKey, journalMax, normalizeFurnitureMarks, type Item } from '../catalog-core.ts'
import { dailyRecord, openRecord, RecordCancelled, reminderRecord } from '../records.ts'

export type Marks = Record<string, number>
const storageKey = 'xingjian.toolbox.journal.v1'

interface Journal {
  marks: Marks
  fixed: string[]
  recent: string[]
  todayCreatures?: TodayCreatures
}

function keys(value: unknown): string[] {
  if (!Array.isArray(value) || value.some(key => typeof key !== 'string')) throw Error()
  return [...new Set<string>(value.map(displayKey))]
}

export function readJournal(raw: string | null): Journal {
  if (raw === null) return { marks: {}, fixed: [], recent: [] }
  const { marks, fixed, recent, todayCreatures } = JSON.parse(raw)
  if (!marks || typeof marks !== 'object' || Array.isArray(marks)) throw Error()
  for (const [key, value] of Object.entries(marks)) {
    const max = journalMax(journalKey(key)) ?? 4
    // Older creature catalogues cap the three visible stars at 3. Radiance is stored as 4.
    const limit = key.startsWith('creatures:') && max === 3 ? 4 : max
    if (typeof value !== 'number' || !Number.isInteger(value) || value < 0 || value > limit) throw Error()
  }
  const today = readToday(todayCreatures)
  return { marks: normalizeFurnitureMarks(marks), fixed: keys(fixed), recent: keys(recent), ...(today && { todayCreatures: today }) }
}

export function useJournal(notify: (message: string) => void) {
  const warning = ref('')
  const marks = shallowRef<Marks>({})
  const fixed = shallowRef<string[]>([])
  const recent = shallowRef<string[]>([])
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
    fixed.value = data.fixed
    recent.value = data.recent
    loaded = true
    publish(data.todayCreatures)
    return true
  })
  const ready = Promise.all([initialized, dailyRecord.ready, reminderRecord.ready]).then(results => results.every(Boolean))

  async function persist(change: (current: Journal) => Partial<Journal>, canCommit?: () => boolean | Promise<boolean>) {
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

  async function record(item: Item, value: number) {
    const previous = marks.value[item.key]
    if (!await persist(({ marks, recent, todayCreatures }) => {
      // A click made before the long press finished saving never confirmed a downgrade.
      if (item.kind === 'creatures' && marks[item.key] === 4 && previous !== 4 && value !== 4) throw new RecordCancelled()
      const gains = item.kind === 'creatures' ? addCreatures(todayCreatures, marks, { [item.key]: value }, new Map([[item.key, item.name]])) : {}
      if (value) marks[item.key] = value
      else delete marks[item.key]
      return { marks, recent: withRecent(item, recent), ...gains }
    })) return false
    if (!item.targets) {
      const label = item.kind === 'creatures' && value === 4 ? '焕彩' : `${value} 星`
      notify(`${item.name} · ${value ? item.max === 1 ? '已标记' : label : '已清除'}`)
    }
    return true
  }

  async function restore(next: Marks, silent = false, canCommit?: () => boolean | Promise<boolean>, source?: 'manual-capture' | 'share-code' | { radiantKey: string }, cleared: readonly string[] = []): Promise<boolean> {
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
    if (source !== 'manual-capture' && source !== 'share-code' && Object.entries(snapshot).some(([key, value]) =>
      value === 4 && key.startsWith('creatures:') && base[key] !== 4 && key !== radiantKey)) return false
    // Recognition already loads this chunk. Keep it out of startup and share-code imports.
    const names = source !== 'share-code' && Object.keys(snapshot).some(key => key.startsWith('creatures:') && snapshot[key] > (base[key] ?? 0))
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

  return { ready, journalReady: initialized, marks, fixed, recent, warning, remember, toggleFixed, record, restore }
}
