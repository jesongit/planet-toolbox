import { cookingBonuses, type RecipeSlot } from './model.ts'

// 这两个旧蟹类 ID 与正式条目同名，收购价不同。与网站菜价表一致，仅在估价选项中排除。
export function cookingSlots(slots: RecipeSlot[], selected: Record<number, number>) {
  return slots.map(slot => {
    const choices = slot.choices.filter(({ itemId }) => itemId !== 48004 && itemId !== 48005)
    const preferred = slot.choices[slot.defaultIndex]
    const index = selected[slot.slot] ?? Math.max(0, choices.indexOf(preferred))
    return { ...slot, choices, index, current: choices[index] }
  })
}

export function cookingValue(slots: ReturnType<typeof cookingSlots>, stamina?: number, star = 1) {
  let cost = 0
  let base = 0
  for (const { qty, current } of slots) {
    if (current?.price === undefined || current.buyback === undefined) return undefined
    cost += current.price * qty
    base += current.buyback * qty
  }
  if (base <= 0 || cost <= 0) return undefined
  // 商店专售材料按购买价计成本，成品售价仍按收购价与熟练度加成计算。
  const bonus = cookingBonuses[star - 1] ?? cookingBonuses[0]
  const price = base * (10000 + bonus) / 10000
  return { price, cost, profit: price - cost, coinsPerStamina: stamina && stamina > 0 ? price / stamina : undefined }
}

export const formatPrice = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 2 }).format
export const formatProfit = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 2, signDisplay: 'exceptZero' }).format
