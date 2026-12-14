import pinyin from 'tiny-pinyin'
import { inScope, type Item, type Scope } from './catalog-core.ts'

export type Entry = Item & { initials: string; spelling: string; words: string; dislikes?: string }
// tiny-pinyin 默认将「茄」读作 jiā，食材和菜名使用 qié。
export function syllablesOf(name: string) {
  return name.split(/(茄)/).filter(Boolean).flatMap(part => part === '茄' ? ['qie'] : pinyin.convertToPinyin(part, ' ', true).split(' '))
}

function score(row: Entry, term: string, negative: boolean) {
  const name = row.name.toLowerCase()
  if (name === term || row.id === term) return 100
  if (name.startsWith(term)) return 80
  if (name.includes(term)) return 70
  if (/^[a-z]+$/.test(term)) {
    if (row.initials === term || row.spelling === term) return 65
    if (row.initials.includes(term) || row.spelling.includes(term)) return 50
  }
  if (negative && row.kind === 'neighbors') return row.dislikes?.includes(term) ? 10 : 0
  return row.words.includes(term) ? 10 : 0
}

export function indexMarket(rows: Item[]) {
  const syllables = new Map<string, string[]>()
  return rows.map(item => {
    if (!syllables.has(item.name)) syllables.set(item.name, syllablesOf(item.name))
    const parts = syllables.get(item.name)!
    const channel = item.section === 'crops' ? '菜市' : item.section === 'shop' ? '商店' : '寄售'
    const words = ['市场', channel, ...item.info, item.extra, item.copy].join(' ').toLowerCase()
    return { ...item, words, initials: parts.map(s => s[0]).join('').toLowerCase(), spelling: parts.join('').toLowerCase() }
  })
}
export function search(query: string, scope: Scope, market: Entry[], entries: Entry[] = []): Item[] {
  const text = query.normalize('NFKC').toLowerCase().trim()
  const pool = scope === 'market' ? market : scope === 'all' && market.length ? entries.concat(market) : entries
  if (!text) return pool.filter(item => inScope(item, scope))
  const terms = text.split(/\s+/)
  const ranked: { item: Item; rank: number }[] = []
  const negative = /不喜欢|反感/.test(text)
  for (const item of pool) {
    if (!inScope(item, scope)) continue
    let rank = 0
    for (const term of terms) {
      const points = score(item, term, negative)
      if (!points) { rank = 0; break }
      rank += points
    }
    if (!rank) continue
    const hit = negative && item.dislikes
      ? { ...item, info: [item.dislikes, ...item.info.filter(line => line !== item.dislikes)] }
      : item
    ranked.push({ item: hit, rank })
  }
  return ranked.sort((a, b) => b.rank - a.rank).map(x => x.item)
}
