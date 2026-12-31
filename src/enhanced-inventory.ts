export type InventoryRow = { id:number; name:string; count:number }
const positive = (value: unknown): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= 0xffffffff

// 只索引物品编号。图鉴编号、配方和成品、种苗和果实属于不同条目。
export function inventoryNames(files: Record<string, unknown>) {
  const names = new Map<number,string>()
  function add(id: unknown, name: unknown) {
    if (!positive(id) || typeof name !== 'string' || !name.trim()) return
    const old = names.get(id)
    names.set(id, old === undefined || old === name ? name : '')
  }
  for (const path of ['items/materials','items/furniture','items/appearance','items/currencies',
    'items/gift-boxes','items/actions','items/entertainment','items/building-blueprints',
    'items/planet-decorations','items/titles','creatures/species','plants/crops','plants/chains',
    'plants/gathering','plants/variants','plants/flowers','cooking/recipes']) {
    const entries = files[path + '.json']
    if (!Array.isArray(entries)) continue
    for (const item of entries) {
      if (!item || typeof item !== 'object') continue
      if (path === 'cooking/recipes') {
        add(item.id, item.itemName)
        add(item.productId, item.name)
      } else add(item.id, item.name)
      if (path === 'items/furniture') add(item.cardId, item.cardName)
      if (path === 'plants/variants') add(item.fruitId, item.fruitName)
      if (path === 'plants/flowers') add(item.materialId, item.materialName)
      if (path === 'plants/chains' && Array.isArray(item.stages))
        for (const stage of item.stages) add(stage?.id, stage?.name)
    }
  }
  // 已在客户端物品索引核实、当前资料包尚未收录的名称。资料包有记录时优先使用。
  for (const [id, name] of [[20072,'露卡'],[900001,'飞流星'],[900004,'漂流星'],
    [900008,'漂流星'],[900009,'漂流星']] as const) {
    if (!names.has(id)) names.set(id, name)
  }
  return names
}

export function inventoryRows(data: unknown, expected: string, names: ReadonlyMap<number,string>): InventoryRow[] {
  if (!expected || !data || typeof data !== 'object' || !('player' in data) || data.player !== expected)
    throw 'account_changed'
  if (!('items' in data) || !Array.isArray(data.items) || !data.items.length || data.items.length > 100000)
    throw 'incomplete'
  const seen = new Set<number>()
  return data.items.map(pair => {
    if (!Array.isArray(pair) || pair.length !== 2) throw 'incomplete'
    const [id, count] = pair
    if (!positive(id) || !positive(count) || seen.has(id)) throw 'incomplete'
    seen.add(id)
    return { id, name:names.get(id) || '', count }
  })
}

export function filterInventory(rows: InventoryRow[], query: string, byCount: boolean) {
  const term = query.trim().toLowerCase()
  const matches = rows.filter(row => row.name.toLowerCase().includes(term) || String(row.id).includes(term))
  if (byCount) matches.sort((a,b) => b.count - a.count || a.id - b.id)
  return matches
}
