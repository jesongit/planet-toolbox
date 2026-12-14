import names from '../.catalog/recognition.json' with { type: 'json' }
import { journalMax } from './catalog-core.ts'

export const items = names.map(([key, name, section]) => {
  const max = journalMax(key)
  if (max === undefined) throw Error(`识别条目缺少标记上限 ${key}`)
  return { key, name, max, section, kind: key.slice(0, key.indexOf(':')) }
})
