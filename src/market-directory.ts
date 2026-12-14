import directory from '../.catalog/market.json' with { type: 'json' }

type Product = { name: string; icon: string; price?: number | null }
export function marketItem(section: keyof typeof directory, id: string): Product | undefined {
  const group: Record<string, Product> = directory[section]
  return Object.hasOwn(group, id) ? group[id] : undefined
}
