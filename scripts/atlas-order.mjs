// Keep the desktop snapshot's exact order, including category-specific tie breaks.
export function orderAtlas(rows, read) {
  const { keys, furnitureAliases } = read('atlas')
  const ranks = new Map(keys.map((key, i) => [key, i]))
  if (ranks.size !== keys.length || rows.length !== keys.length) throw Error('离线图鉴顺序与数据快照不一致')
  for (const row of rows) if (!ranks.has(row.key)) throw Error(`离线图鉴缺少顺序 ${row.key}`)
  rows.sort((a, b) => ranks.get(a.key) - ranks.get(b.key))
  for (const [alias, key] of Object.entries(furnitureAliases)) {
    if (!ranks.has(alias) || !ranks.has(key)) throw Error(`无效家具别名 ${alias}`)
  }
  return furnitureAliases
}
