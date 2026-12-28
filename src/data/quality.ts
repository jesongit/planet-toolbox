export const qualityNames = ['白色', '蓝色', '紫色', '金色', '焕彩'] as const

export function validQualityRank(value: unknown) {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < qualityNames.length
    ? value : undefined
}

export function qualityName(value: unknown) {
  const rank = validQualityRank(value)
  return rank === undefined ? undefined : qualityNames[rank]
}

type MarketEntry = { id: number; kind: string; shiny?: boolean; qualityRank?: number }

export function marketQualities(rows: MarketEntry[]) {
  const creatures = new Map<number, number>()
  const items = new Map<number, number>()
  for (const row of rows) {
    const rank = validQualityRank(row.qualityRank)
    if (rank === undefined) continue
    // 生物的 shiny 表示支持焕彩，基础品质仍由该物种的 qualityRank 决定。
    if (row.kind === 'creature') creatures.set(row.id, rank)
    if (row.kind === 'item' && !row.shiny) items.set(row.id, rank)
  }
  return { creatures, items }
}
