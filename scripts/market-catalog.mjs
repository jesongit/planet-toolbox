import consignments from '../offline/data/consignment-catalog.ts'

// Static item descriptions only. Live listings and prices never enter this snapshot.
export function buildDirectory(read) {
  const market = read('market')
  if (Object.keys(market.consignments).length !== consignments.items.length) throw Error('寄售目录数量不一致')
  for (const { id, name, icon } of consignments.items) {
    const entry = market.consignments[id]
    if (entry?.name !== name || entry.icon !== icon) throw Error(`寄售目录与离线快照不一致 ${id}`)
  }
  return market
}
