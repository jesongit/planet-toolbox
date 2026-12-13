import { test } from 'node:test'
import assert from 'node:assert/strict'
import { items } from '../src/model.ts'
import { cookingSlots, cookingValue, formatPrice, formatProfit } from '../src/cooking.ts'

const dishes = items.filter(item => item.kind === 'cooking')
const dish = name => dishes.find(item => item.name === name)

test('熟练度按手账一至四星加成，未记录按一星，体力性价比取售价除以体力', () => {
  const item = dish('炒鲜蔬')
  const slots = cookingSlots(item.slots, {})
  assert.equal(item.stamina, 40)
  assert.deepEqual([0, 1, 2, 3, 4].map(star => {
    const result = cookingValue(slots, item.stamina, star)
    return [formatPrice(result.price), formatProfit(result.profit), formatPrice(result.coinsPerStamina)]
  }), [
    ['48', '0', '1.2'], ['48', '0', '1.2'], ['52.8', '+4.8', '1.32'],
    ['55.2', '+7.2', '1.38'], ['57.6', '+9.6', '1.44'],
  ])
  const value = cookingValue(slots, item.stamina, 4)
  assert.equal(value.coinsPerStamina, 1.44)
  assert.equal(formatProfit(value.profit), '+9.6')
  assert.equal(cookingValue(slots, 0).coinsPerStamina, undefined)
  const replacement = slots[0].choices.findIndex(x => x.price > 24)
  assert.ok(replacement >= 0)
  const changed = cookingSlots(item.slots, { [slots[0].slot]: replacement })
  assert.equal(changed[1].current.name, '胡萝卜')
  assert.equal(cookingValue(changed, 40).cost, slots[0].choices[replacement].price + 24)
})

test('商店购买价计成本，收购价计成品，支持多份及亏损', () => {
  const item = dish('刺锅海胆蒸蛋')
  const slots = cookingSlots(item.slots, {})
  const egg = slots.find(slot => slot.current.name === '蛋')
  assert.equal(egg.current.price, 10)
  assert.equal(egg.current.buyback, 2)
  assert.equal(formatProfit(cookingValue(slots, 70).profit), '-8')
  const value = cookingValue(slots, 70, 4)
  assert.equal(value.cost, 128)
  assert.equal(value.price, 144)
  assert.equal(formatPrice(value.coinsPerStamina), '2.06')
  assert.equal(cookingValue([{ ...egg, qty: 2 }]).profit, -16)
})

test('排除同名旧蟹，不将缺价、缺配方或缺候选算作零', () => {
  for (const item of dishes) {
    for (const slot of cookingSlots(item.slots, {})) {
      assert.ok(!slot.choices.some(x => [48004, 48005].includes(x.itemId)))
      const original = item.slots.find(x => x.slot === slot.slot)
      assert.equal(slot.current, original.choices[original.defaultIndex])
    }
  }
  for (const name of ['神秘的茶', '家常什锦砂锅']) assert.equal(cookingValue(cookingSlots(dish(name).slots, {})), undefined)
  const slots = cookingSlots(dish('炒鲜蔬').slots, {})
  for (const key of ['price', 'buyback']) {
    assert.equal(cookingValue([...slots, { qty: 1, current: { ...slots[0].current, [key]: undefined } }]), undefined)
  }
})
