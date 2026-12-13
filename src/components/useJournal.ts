import { ref, shallowRef } from 'vue'
import { items, displayKey, journalKey, normalizeFurnitureMarks, type Item } from '../model'

export type Marks = Record<string, number>
const byKey = new Map(items.map(item => [item.key, item]))
const storageKey = 'xingjian.toolbox.journal.v1'

interface Journal {
  marks: Marks
  fixed: string[]
  recent: string[]
}

function keys(value: unknown): string[] {
  if (!Array.isArray(value) || value.some(key => typeof key !== 'string')) throw Error()
  return [...new Set<string>(value.map(displayKey))]
}

function load(): Journal {
  const raw = localStorage.getItem(storageKey)
  if (raw === null) return { marks: {}, fixed: [], recent: [] }
  const { marks, fixed, recent } = JSON.parse(raw)
  if (!marks || typeof marks !== 'object' || Array.isArray(marks)) throw Error()
  for (const [key, value] of Object.entries(marks)) {
    if (typeof value !== 'number' || !Number.isInteger(value) || value < 0 || value > (byKey.get(journalKey(key))?.max ?? 4)) throw Error()
  }
  return { marks: normalizeFurnitureMarks(marks), fixed: keys(fixed), recent: keys(recent) }
}

export function useJournal(notify: (message: string) => void) {
  const warning = ref('')
  let blocked = false
  let data: Journal = { marks: {}, fixed: [], recent: [] }
  try {
    data = load()
  } catch {
    blocked = true
    warning.value = '手账读取失败，已暂停写入。请检查本机数据和权限后重新打开。'
  }
  const marks = shallowRef(data.marks)
  const fixed = shallowRef(data.fixed)
  const recent = shallowRef(data.recent)

  function persist(changes: Partial<Journal>): boolean {
    if (blocked) return false
    const next = { marks: marks.value, fixed: fixed.value, recent: recent.value, ...changes }
    try {
      localStorage.setItem(storageKey, JSON.stringify(next))
    } catch {
      notify('')
      warning.value = '手账保存失败，本次更改未生效。请检查存储空间和权限。'
      return false
    }
    marks.value = next.marks
    fixed.value = next.fixed
    recent.value = next.recent
    warning.value = ''
    return true
  }

  function withRecent(item: Item) {
    return [item.key, ...recent.value.filter(key => key !== item.key)].slice(0, 50)
  }

  function remember(item: Item) {
    return persist({ recent: withRecent(item) })
  }

  function toggleFixed(item: Item) {
    const keys = (item.parts ?? [item]).map(part => part.key)
    const remove = keys.some(key => fixed.value.includes(key))
    const next = remove ? fixed.value.filter(key => !keys.includes(key)) : [...keys, ...fixed.value]
    if (persist({ fixed: next })) notify(remove ? '已取消固定' : '已加入固定清单')
  }

  function record(item: Item, value: number) {
    const next = { ...marks.value }
    if (value) next[item.key] = value
    else delete next[item.key]
    if (!persist({ marks: next, recent: withRecent(item) })) return false
    if (item.targets) return true
    notify(`${item.name} · ${value ? item.max === 1 ? '已标记' : `${value} 星` : '已清除'}`)
    return true
  }

  function restore(next: Marks, silent = false): boolean {
    if (!persist({ marks: { ...next } })) return false
    if (!silent) notify('已合并手账')
    return true
  }

  return { marks, fixed, recent, warning, remember, toggleFixed, record, restore }
}
