import type development from './development.ts'

export type RuntimeData = Omit<typeof development, 'plants'>

// 各转换器分别检查领域内容，这里检查跨索引的一致性和传给原生端的图片范围。
export function validateData({ items, journal, recognition, market, atlas }: RuntimeData, files: Record<string, unknown>) {
  const index = (files['assets/images.json'] as { files?: Record<string, { hd?: string }> })?.files
  const ids = new Set<string>()
  function image(url: string) {
    if (!url) return
    const match = /^http:\/\/planetimg\.localhost\/([a-f0-9]{64})$/.exec(url)
    if (!match) throw Error('游戏资料包含无效的图片地址')
    const id = match[1]
    const path = index?.[id]?.hd
    if (typeof path !== 'string' || path[0] !== id[0] || !/^[a-f0-9]\/[a-f0-9]{64}\.webp$/.test(path)) {
      throw Error(`高清图片索引无效 ${id}`)
    }
    ids.add(id)
  }
  const limits: Record<string, Record<string, number>> = journal.limits
  const keys = new Map<string, string>()
  for (const row of items.rows) {
    const { key, kind, id, max, name, icon } = row
    if (!name || key !== `${kind}:${id}` || keys.has(key) || !Number.isSafeInteger(max) || max < 0 || limits[kind]?.[id] !== max) {
      throw Error(`图鉴条目与手账不一致 ${key}`)
    }
    for (const slot of row.slots ?? []) {
      if (!Object.hasOwn(items.rules, slot.key)) throw Error(`缺少料理食材规则 ${key}`)
    }
    keys.set(key, name)
    image(icon)
  }
  if (!keys.size || keys.size !== recognition.length) throw Error('图鉴识别词表不完整')
  for (const [key, name] of recognition) {
    if (keys.get(key) !== name || !keys.delete(key)) throw Error(`图鉴识别词表不匹配 ${key}`)
  }
  for (const group of [market.crops, market.consignments, market.shop]) {
    for (const product of Object.values(group)) image(product.icon)
  }
  for (const icon of Object.values(atlas.icons)) image(icon)
  for (const map of atlas.maps) {
    image(map.background)
    for (const pin of map.pins) image(pin.icon)
  }
  if (!ids.size) throw Error('游戏资料缺少图片')
  return [...ids]
}
