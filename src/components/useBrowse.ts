import { computed, ref, watch } from 'vue'
import { items, displayKey, groupOffers, quickCards, indexMarket, inScope, pinsFirst, scopeOrder, search, type Scope, type Item } from '../model'
import type { Preferences } from '../preferences'
import { useMarket } from '../market'

const displayItems = items.filter(item => displayKey(item.key) === item.key)
export const pages = { daily: '每日', tools: '工具', explore: '探索', market: '市场', atlas: '图鉴', settings: '设置' }
export const channels = { crops: '菜市', consignments: '寄售', shop: '商店' }
export const books = { creatures: '生物', crops: '作物', flowers: '花卉', cooking: '菜肴', furniture: '家具', clothing: '服饰', appearance: '外观', other: '其他', neighbors: '友邻', islands: '星屿', achievements: '成就' }
export const filters = { all: '全部进度', missing: '未标记', partial: '未满星', marked: '已标记' }
export const sectionOf = (item: Item) => item.kind === 'appearance' && item.section === 'clothing' ? 'clothing' : item.kind
export function labelOf(item: Item) {
  if (item.kind === 'market') return channels[item.section as keyof typeof channels] || '市场'
  return ({ ...pages, ...books })[sectionOf(item)]
}

export function useBrowse(journal: { fixed: { value: string[] }; recent: { value: string[] } }, valueOf: (item: Item) => number, prefs: Preferences) {
  const { fixed, recent } = journal
  const { rows: listings, busy: refreshing, status, refresh } = useMarket(prefs)
  const marketIndex = computed(() => indexMarket(listings.value))
  const products = computed(() => groupOffers(listings.value))
  const byKey = computed(() => new Map([...displayItems, ...products.value].map(item => [item.key, item])))
  const query = ref('')
  const scope = ref<Scope>(prefs.startup)
  const tab = ref<keyof typeof pages | 'quick'>('daily')
  const book = ref<keyof typeof books>('creatures')
  const islandView = computed(() => tab.value === 'explore' || (tab.value === 'atlas' && book.value === 'islands'))
  function navigate(page: keyof typeof pages, category = book.value) {
    if (page !== tab.value || category !== book.value) query.value = ''
    book.value = category
    tab.value = page
  }
  const channel = ref<keyof typeof channels>('crops')
  const filter = ref<keyof typeof filters>('all')
  const quick = computed(() => tab.value === 'quick' && !query.value.trim())
  const shortcuts = computed(() => [...new Set([...fixed.value, ...(prefs.showRecent ? recent.value : [])])]
    .map(key => byKey.value.get(key)).filter((item): item is Item => !!item))
  const source = computed(() => {
    if (islandView.value || tab.value === 'settings' || tab.value === 'daily' || tab.value === 'tools') return []
    if (quick.value) {
      const names = new Set(shortcuts.value.map(item => item.name))
      const related = [...byKey.value.values()].filter(item => names.has(item.name) && inScope(item, scope.value))
      const order = new Map([...names].map((name, i) => [name, i]))
      return related.sort((a, b) => order.get(a.name)! - order.get(b.name)!)
    }
    if (tab.value === 'quick') {
      const matches = search(query.value, scope.value, ['all', 'market'].includes(scope.value) ? marketIndex.value : [])
      return groupOffers([...new Set(matches.map(item => displayKey(item.key) === item.key ? item : byKey.value.get(displayKey(item.key)) ?? item))])
    }
    if (tab.value === 'market') return products.value.filter(item => item.section === channel.value)
    const kind = tab.value === 'atlas' ? book.value : tab.value
    return displayItems.filter(item => sectionOf(item) === kind)
  })
  const rows = computed(() => {
    const result = filter.value === 'all' ? source.value : source.value.filter(item => {
      if (filter.value === 'marked') return valueOf(item) > 0
      if (filter.value === 'missing') return item.max > 0 && !valueOf(item)
      if (item.targets) return valueOf(item) < item.max
      return item.max > 1 && valueOf(item) < item.max
    })
    const ordered = pinsFirst(result, fixed.value)
    return tab.value === 'quick' ? quickCards(ordered) : ordered
  })
  const canFilter = computed(() => filter.value !== 'all' || source.value.some(item => item.max))
  const marketVisible = computed(() => tab.value === 'market' || (tab.value === 'quick' &&
    (scope.value === 'market' || source.value.some(item => item.kind === 'market'))))
  function changeScope(next: Scope) {
    scope.value = next
    tab.value = 'quick'
    filter.value = 'all'
  }
  function cycle(step: number) {
    changeScope(scopeOrder[(scopeOrder.indexOf(scope.value) + step + scopeOrder.length) % scopeOrder.length])
  }
  // 文字变化只保留明确选中的搜索范围，菜单与进度不应隐式限制搜索。
  watch(query, () => {
    if (!islandView.value) tab.value = 'quick'
    filter.value = 'all'
  }, { flush: 'sync' })
  watch([tab, channel, book], () => { filter.value = 'all' }, { flush: 'sync' })
  return { navigate, islandView, query, scope, tab, book, channel, filter, rows, shortcuts, quick, changeScope, cycle,
    canFilter, refreshing, marketVisible, status, refresh }
}
