import test from 'node:test'
import assert from 'node:assert/strict'
import { hybridRoutes } from '../src/hybrid-routes.ts'
import { items } from '../src/model.ts'
import { flowerRecipeGroups } from '../offline/lib/flower-recipes.ts'

test('路线树按网站顺序展示所有目标花色和完整配对，同色保留两株', () => {
  const routes = hybridRoutes(items)
  assert.equal(routes.length, 23)
  assert.equal(new Set(routes.map(r => r.species)).size, 13)
  assert.deepEqual(routes.slice(0, 2).map(r => r.result.name), ['摇蓝百子莲', '黑绒百子莲'])
  const flowers = new Map(items.filter(i => i.kind === 'flowers').map(i => [i.name, Number(i.id)]))
  const seen = new Set()
  for (const route of routes) {
    assert.equal(route.nodes.length, route.columns * 2 - 1)
    assert.equal(route.joins.length, route.columns - 1)
    assert.ok(route.nodes.every(node => node.icon && node.color && node.column > 0 && node.column < route.columns))
    for (const { left, right, depth } of route.joins) {
      assert.ok(left < right)
      const id = (col, level) => flowers.get(route.nodes.find(n => n.column === col && n.depth === level).name)
      seen.add([id(left, depth), id(right, depth), id((left + right) / 2, depth - 1)].join(','))
    }
  }
  assert.deepEqual(seen, new Set(flowerRecipeGroups.flatMap(g => g.recipes.map(r => r.join(',')))))
  const black = routes.find(r => r.result.name === '黑绒百合')
  assert.equal(black.nodes.filter(n => n.color === '青').length, 4)
  assert.equal(black.nodes.filter(n => n.color === '紫霞').length, 2)
  assert.ok(routes.some(r => r.nodes.some(n => n.name === '紫罗兰' && n.color === '紫')))
})

test('缺少亲本或资料归属错误时跳过整条路线，不把中间产物当作基础花色', () => {
  const routes = hybridRoutes(items.filter(i => i.name !== '青百合'))
  assert.equal(routes.length, 22)
  assert.equal(routes.some(r => r.result.name === '黑绒百合'), false)
  assert.equal(hybridRoutes([]).length, 0)
  assert.equal(hybridRoutes(items.map(i => i.name === '青百合' ? { ...i, name: '青雏菊' } : i)).length, 22)
})
