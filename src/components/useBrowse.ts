import { computed, ref, watch, type Ref } from 'vue'
import { atlasSorts, sortAtlas, type AtlasSort } from '../atlas-sort.ts'
import { displayKey, groupOffers, quickCards, pinsFirst, type Item } from '../catalog-core.ts'
import type { Preferences } from '../preferences.ts'
import { useMarket } from '../market.ts'
import { useOfflineData } from './useOfflineData.ts'
import { journalTrace } from '../journal-actions.ts'

export const pages = { recommend: '日常', tools: '工具', market: '市场', atlas: '更多', settings: '设置' }
export const toolPages = (enhanced: boolean) => ['常规', '优化', ...(enhanced ? ['增强'] : []), '探索']
export const channels = { crops: '菜市', consignments: '寄售', shop: '商店' }
export const books = { creatures: '生物', crops: '作物', flowers: '花卉', hybrids: '杂交', cooking: '菜肴', furniture: '家具', clothing: '服饰', appearance: '外观', other: '其他', neighbors: '友邻', islands: '星屿', achievements: '成就' }
const defaultFilters = { all: '全部进度', missing: '未标记', partial: '未满星', marked: '已标记' }
const creatureFilters = { ...defaultFilters, full: '已满星', radiant: '焕彩' }
export const sectionOf = (item: Item) => item.kind === 'appearance' && item.section === 'clothing' ? 'clothing' : item.kind
export function isPartial(item: Item, value: number) {
  if (item.targets) return value < item.max
  // 焕彩是额外品质，普通生物三星已满星。
  const fullStars = item.kind === 'creatures' ? 3 : item.max
  return fullStars > 1 && value < fullStars
}
export function labelOf(item: Item) {
  if (item.kind === 'market') return channels[item.section as keyof typeof channels] || '市场'
  return ({ ...pages, ...books })[sectionOf(item)]
}

export function useBrowse(journal: { fixed: { value: string[] }; recent: { value: string[] } }, valueOf: (item: Item) => number, prefs: Preferences, visible: Ref<boolean>) {
  const { fixed, recent } = journal
  const query = ref('')
  const tab = ref<keyof typeof pages | 'quick'>('recommend')
  const book = ref<keyof typeof books>('creatures')
  const islandView = computed(() => tab.value === 'atlas' && book.value === 'islands')
  const hybridView = computed(() => tab.value === 'atlas' && book.value === 'hybrids')
  const initialSpecies = ref('')
  function navigate(page: keyof typeof pages, category = book.value, species = '') {
    if (page !== tab.value || category !== book.value) query.value = ''
    initialSpecies.value = species
    book.value = category
    tab.value = page
  }
  const channel = ref<keyof typeof channels>('crops')
  const filters = computed(() => tab.value === 'atlas' && book.value === 'creatures' ? creatureFilters : defaultFilters)
  const filter = ref<keyof typeof creatureFilters>('all')
  const quick = computed(() => tab.value === 'quick' && !query.value.trim())
  const shortcutKeys = computed(() => [...new Set([...fixed.value, ...(prefs.showRecent ? recent.value : [])])])
  const demand = computed(() => tab.value === 'market' || (tab.value === 'quick' &&
    (!quick.value || shortcutKeys.value.some(key => key.startsWith('market:')))))
  const { rows: listings, busy: refreshing, status, refresh } = useMarket(prefs, demand, visible)
  const needsCatalog = computed(() => (tab.value === 'atlas' && !islandView.value && !hybridView.value) ||
    (tab.value === 'quick' && (!quick.value || shortcutKeys.value.length > 0)))
  const catalog = useOfflineData(needsCatalog, () => import('../model.ts'))
  const marketIndex = computed(() => catalog.data.value?.indexMarket(listings.value) ?? [])
  const products = computed(() => groupOffers(listings.value))
  const displayItems = computed(() => catalog.data.value?.searchableItems ?? [])
  const byKey = computed(() => new Map([...displayItems.value, ...products.value].map(item => [item.key, item])))
  const shortcuts = computed(() => shortcutKeys.value.map(key => byKey.value.get(key)).filter((item): item is Item => !!item))
  const source = computed(() => {
    if (islandView.value || hybridView.value || tab.value === 'settings' || tab.value === 'recommend' || tab.value === 'tools') return []
    if (quick.value) {
      const names = new Set(shortcuts.value.map(item => item.name))
      const related = [...byKey.value.values()].filter(item => names.has(item.name))
      const order = new Map([...names].map((name, i) => [name, i]))
      return related.sort((a, b) => order.get(a.name)! - order.get(b.name)!)
    }
    if (tab.value === 'quick') {
      const matches = catalog.data.value?.search(query.value, marketIndex.value) ?? []
      return groupOffers([...new Set(matches.map(item => displayKey(item.key) === item.key ? item : byKey.value.get(displayKey(item.key)) ?? item))])
    }
    if (tab.value === 'market') return products.value.filter(item => item.section === channel.value)
    const kind = tab.value === 'atlas' ? book.value : tab.value
    return displayItems.value.filter(item => sectionOf(item) === kind)
  })
  const sorts = computed(() => tab.value === 'atlas' && source.value.length ? atlasSorts(source.value) : undefined)
  const sort = ref<AtlasSort>('default')
  const rows = computed(() => {
    const result = filter.value === 'all' ? source.value : source.value.filter(item => {
      if (filter.value === 'marked') return valueOf(item) > 0
      if (filter.value === 'missing') return item.max > 0 && !valueOf(item)
      if (filter.value === 'full') return item.kind === 'creatures' && !isPartial(item, valueOf(item))
      if (filter.value === 'radiant') return item.kind === 'creatures' && valueOf(item) === 4
      return isPartial(item, valueOf(item))
    })
    if (tab.value === 'atlas') return pinsFirst(sortAtlas(result, sort.value, valueOf), fixed.value)
    // Only promote matches. Empty search and ordinary browsing keep their pin order.
    const priority = tab.value === 'quick' && !quick.value ? [...new Set([...recent.value, ...fixed.value])] : fixed.value
    const ordered = pinsFirst(result, priority)
    return tab.value === 'quick' ? quickCards(ordered) : ordered
  })
  const canFilter = computed(() => filter.value !== 'all' || source.value.some(item => item.max))
  const marketVisible = computed(() => tab.value === 'market' ||
    (tab.value === 'quick' && (source.value.some(item => item.kind === 'market') ||
      (demand.value && /寄售.*(?:失败|限流)/.test(status.value)))))
  function openSearch() {
    tab.value = 'quick'
    filter.value = 'all'
  }
  function cyclePage() {
    const order = Object.keys(pages) as (keyof typeof pages)[]
    const current = tab.value === 'quick' ? -1 : order.indexOf(tab.value)
    navigate(order[(current + 1) % order.length])
  }
  function cycleBook() {
    if (tab.value !== 'atlas') return
    const order = Object.keys(books) as (keyof typeof books)[]
    navigate('atlas', order[(order.indexOf(book.value) + 1) % order.length])
  }
  watch(query, openSearch, { flush: 'sync' })
  watch(filter, next => {
    if (next === 'radiant') journalTrace()('radiant_filter')
  })
  watch(source, items => {
    if (tab.value !== 'atlas' || !items.length || book.value === 'neighbors' || book.value === 'achievements') return
    const known = items.filter(item => item.qualityRank !== undefined).length
    journalTrace()(!known ? 'atlas_quality_missing' : known === items.length ? 'atlas_quality_full' : 'atlas_quality_partial')
  })
  watch([sort, book, tab], ([order, category, page], [, previousCategory, previousPage]) => {
    if (page === 'atlas' && page === previousPage && category === previousCategory) journalTrace()(`atlas_sort_${order}`)
  }, { flush: 'post' })
  watch([tab, channel, book], () => {
    filter.value = 'all'
    sort.value = 'default'
  }, { flush: 'sync' })
  return { navigate, islandView, hybridView, initialSpecies, query, tab, book, channel, sorts, sort, filters, filter, rows, shortcuts, quick, openSearch, cyclePage, cycleBook,
    canFilter, refreshing, marketVisible, status, refresh, catalogStatus: catalog.status, retryCatalog: catalog.retry }
}
