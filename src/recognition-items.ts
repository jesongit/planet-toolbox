import { recognition as names } from './runtime-data.ts'
import { journalKey, journalMax } from './catalog-core.ts'

export const items = names.map(([key, name, section]) => {
  const max = journalMax(key)
  if (max === undefined) throw Error(`识别条目缺少标记上限 ${key}`)
  const kind = key.slice(0, key.indexOf(':'))
  const primary = kind === 'furniture' && !max ? journalKey(key) : key
  return { key, name, max, section, kind, ...(primary !== key ? { aliasOf: primary } : {}) }
})
