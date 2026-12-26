import { flowerRecipeGroups } from '../offline/lib/flower-recipes.ts'
import type { Item } from './catalog-core.ts'

type Flower = { name: string; icon: string; color: string }
type Node = Flower & { column: number; depth: number }
type Join = { left: number; right: number; depth: number }

// Follow each terminal flower back to its parents. Each occurrence occupies a
// separate slot, including the second plant in a same-colour pairing.
export function hybridRoutes(items: readonly Item[]) {
  const flowers = new Map(items.filter(item => item.kind === 'flowers' && item.max > 0)
    .map(item => [Number(item.id), item]))
  const groups = [...flowerRecipeGroups].sort((a, b) => Number(b.species === '百子莲') - Number(a.species === '百子莲'))
  return groups.flatMap(({ species, recipes }) => {
    const pairs = new Map(recipes.map(([a, b, result]) => [result, [a, b] as const]))
    const parents = new Set(recipes.flatMap(([a, b]) => [a, b]))
    return recipes.flatMap(([, , goal]) => {
      if (parents.has(goal)) return []
      const nodes: Node[] = [], joins: Join[] = []
      const path = new Set<number>(), steps = new Set<string>()
      let columns = 0, levels = 0
      function place(id: number, depth: number): Node | undefined {
        const flower = flowers.get(id)
        if (!flower?.name.endsWith(species) || path.has(id)) return
        const { name, icon } = flower
        const color = name === '紫罗兰' ? '紫' : name.slice(0, -species.length)
        if (!color) return
        levels = Math.max(levels, depth)
        const pair = pairs.get(id)
        let column: number
        if (pair) {
          path.add(id)
          const left = place(pair[0], depth + 1), right = place(pair[1], depth + 1)
          path.delete(id)
          if (!left || !right) return
          column = (left.column + right.column) / 2
          joins.push({ left: left.column, right: right.column, depth: depth + 1 })
          steps.add(`${left.color}与${right.color}可培育出${color}`)
        } else column = columns++ + 0.5
        const node = { name, icon, color, column, depth }
        nodes.push(node)
        return node
      }
      const result = place(goal, 0)
      if (!result) return []
      return [{ species, goal, result, columns, levels, nodes, joins, label: [...steps].join('。') }]
    })
  })
}
