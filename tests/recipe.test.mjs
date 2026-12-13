import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { items, search } from '../src/model.ts'

const data = name => JSON.parse(readFileSync(new URL(`../offline/data/${name}.json`, import.meta.url), 'utf8'))
const recipes = new Map(items.filter(item => item.kind === 'cooking').map(item => [item.name, item]))

test('相同条件按槽号分别应用推荐，备选食材仍可反查', () => {
  const dish = recipes.get('炒鲜蔬')
  assert.deepEqual(dish.slots.map(slot => slot.choices[slot.defaultIndex].name), ['卷心菜', '胡萝卜'])
  assert.ok(dish.options.every(text => text.includes('番茄')))
  assert.ok(search('番茄').includes(dish))
  const tea = recipes.get('和煦花果茶')
  assert.deepEqual(tea.slots.map(slot => slot.choices[slot.defaultIndex].name), ['苹果', '白雏菊'])
})

test('三、四槽保留品阶和数量，无推荐时仅默认显示首个候选', () => {
  const tea = recipes.get('甜瓜珍色花茶')
  assert.equal(tea.slots.length, 3)
  assert.equal(tea.slots[1].label, '紫色 · 鲜花 ×1')
  assert.ok(tea.slots.every(slot => slot.recommendedId === null && slot.defaultIndex === 0))
  assert.equal(recipes.get('鲜风龙虾锅').slots.length, 4)
  assert.deepEqual(recipes.get('神秘的茶').slots, [])
  assert.ok(recipes.get('家常什锦砂锅').slots.every(slot => !slot.choices.length && slot.defaultIndex === -1))
})

test('全量核对网站配方的固定食材、可替换范围、推荐与来源', () => {
  const materials = data('materials')
  const ingredients = data('recipe-ingredients')
  const byId = new Map(items.map(item => [item.key, item]))
  for (const recipe of data('cooking')) {
    const dish = byId.get(`cooking:${recipe.id}`)
    assert.equal(dish.slots.length, recipe.conds.length)
    recipe.conds.forEach((cond, index) => {
      const slot = dish.slots[index]
      const assigned = recipe.exactConfig.assignmentBySlot?.[cond.slot] ?? null
      assert.equal(slot.recommendedId, assigned)
      assert.equal(slot.fixed, Boolean(cond.itemId))
      const ids = cond.itemId ? [cond.itemId] : (ingredients[cond.cond] ?? []).map(x => x.itemId)
      assert.deepEqual(slot.choices.map(x => x.itemId), ids)
      assert.equal(slot.choices[slot.defaultIndex]?.itemId, assigned ?? ids[0])
      for (const choice of slot.choices) {
        const material = materials[choice.itemId]
        assert.equal(choice.source, material?.source || material?.sourceDesc || '来源待补录')
        assert.equal(choice.candidate, material?.status === '候选')
      }
    })
  }
})
