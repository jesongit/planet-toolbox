import { createHash } from 'node:crypto'
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import pinyin from 'tiny-pinyin'
import { orderAtlas } from './atlas-order.mjs'
import { friendInfo } from './friends.mjs'
import { extraGroups } from './extras.mjs'
import { buildDirectory } from './market-catalog.mjs'
import consignments from '../offline/data/consignment-catalog.ts'
import { creatureDetails } from '../src/data/creature.ts'
import { marketQualities, validQualityRank } from '../src/data/quality.ts'

const root = fileURLToPath(new URL('../offline/', import.meta.url))
const output = fileURLToPath(new URL('../.catalog/', import.meta.url))
const read = name => JSON.parse(readFileSync(join(root, 'data', `${name}.json`), 'utf8'))
const groups = { creatures: '动物 生物', cooking: '菜谱', neighbors: '友邻', furniture: '家具', appearance: '外观',
  achievements: '成就', crops: '作物', flowers: '花卉', other: '其他 采集' }
const market = buildDirectory(read)
const marketRanks = marketQualities(consignments.items)
const marketItems = Object.values(market).flatMap(group => Object.values(group))
const rows = []
const ingredients = read('recipe-ingredients')
const materials = read('materials')
const prices = read('cooking-prices')
const rules = {}
// 与网站 cookingData 共用槽位分配规则。相同条件共享候选，推荐值按菜谱和槽号单独保存。
function recipeOptions(recipe) {
  return recipe.conds.map(slot => {
    const key = slot.itemId ? `id:${slot.itemId}` : slot.cond
    if (!rules[key]) {
      const choices = slot.itemId ? [{ itemId: slot.itemId, name: slot.itemName }] : ingredients[key] ?? []
      rules[key] = choices.map(({ itemId, name }) => {
        const material = materials[itemId]
        const buyback = prices.buyback[itemId]
        const price = material?.source === '格连商店购买' ? prices.shop[itemId] : buyback
        return { itemId, name, price, buyback, source: material?.source || material?.sourceDesc || '来源待补录', candidate: material?.status === '候选' }
      })
    }
    return {
      key, slot: slot.slot, qty: slot.qty, fixed: Boolean(slot.itemId),
      label: [slot.tierLabel, slot.label || slot.itemName].filter(Boolean).join(' · ') + ` ×${slot.qty}`,
      recommendedId: recipe.exactConfig?.assignmentBySlot?.[slot.slot] ?? null,
    }
  })
}
const joined = (...parts) => [...new Set(parts.filter(Boolean))].join(' · ')
const line = (title, text) => text && `${title}　${text}`
function conciseList(text) {
  if (!text || text.length <= 24) return text
  const parts = text.split('；')
  return parts.length > 2 ? `${parts.slice(0, 2).join('；')} 等${parts.length}项` : text
}
function describe(kind, x, friend) {
  switch (kind) {
    case 'creatures': {
      const size = x.codexSizeRange
      const extra = joined(x.method, x.season)
      return { extra, info: [joined(x.habitat, x.time, x.weather), extra, joined(x.cat, x.region),
        size && `尺寸　${size.minCm}–${size.maxCm} 厘米`] }
    }
    case 'cooking': {
      const extra = x.exactText || x.summary || x.obtain
      return { extra: conciseList(extra), info: [joined(x.appliance, x.typeCn), extra, x.exactText && line('可用食材', x.summary),
        line('食材来源', x.rawSourceHint), x.obtain !== extra && line('获取', x.obtain)] }
    }
    case 'neighbors': {
      const likes = friend.like.map(g => g.name)
      const extra = x.birthday && `生日　${x.birthday.month} 月 ${x.birthday.day} 日`
      return { extra, info: [line('喜欢', likes.slice(0, 2).join('、')) || '暂无具名喜好', extra,
        line('还喜欢', likes.slice(2).join('、')), line('不喜欢', friend.dislike.map(g => g.name).join('、'))] }
    }
    case 'furniture': {
      const extra = x.matsText || x.setName
      const summary = x.source.length > 24 ? x.source.split('；')[0] : x.source
      return { extra: conciseList(extra), info: [summary || joined(x.group, x.tag), extra, x.source !== summary && x.source,
        x.cardSource !== x.source && line('创想卡', x.cardSource),
        joined(x.setName, x.tag, x.tag2)] }
    }
    case 'appearance': {
      const section = ['妆容发型', '工具皮肤'].includes(x.category) ? 'appearance' : 'clothing'
      const extra = joined(x.setName, x.source)
      return { section, extra, info: [joined(x.category, x.tag2.split(',')[0] || x.tag.split(',')[0]), extra, joined(x.tag, x.tag2)] }
    }
    default: return x
  }
}
const extras = extraGroups(read, materials)
const codex = read('codex')
const miscIds = new Set(codex.filter(x => x.category === 'materials').map(x => x.id))
const plantIds = new Set(codex.filter(x => x.category === 'plants' && !x.homepageExclusion).map(x => x.id))
function markLimit(kind, x) {
  // 作物和花卉的手账沿用植株键，正式图鉴按果实和花材编号收录。
  if (kind === 'crops' || kind === 'flowers') return Number(plantIds.has(x.codexId))
  if (kind === 'other') return Number(miscIds.has(x.id) || (x.section === 'plants' && plantIds.has(x.id)))
  return x.targets?.length ?? ({ creatures: 4, cooking: 4, furniture: 1, appearance: 1 })[kind] ?? 0
}
for (const [kind, label] of Object.entries(groups)) {
  const data = extras[kind] ?? read(kind)
  for (const x of data.items ?? data) {
    const id = String(x.id ?? x.npcId)
    if (!/^\d+$/.test(id) || !x.name) throw Error(`无效条目 ${kind} ${id}`)
    const friend = kind === 'neighbors' ? friendInfo(x) : undefined
    const { section, extra, info: details } = describe(kind, x, friend)
    const info = [...new Set(details.filter(Boolean))]
    const icon = x.icon || x.avatar || ''
    const letters = x.name.normalize('NFKC').replace(/[^\p{L}\p{N}]/gu, '')
    const syllables = pinyin.convertToPinyin(letters, ' ', true).toLowerCase().split(' ')
    const aliases = [label, section === 'clothing' && '服饰', x.en, x.group, x.typeCn, extra,
      ...(x.aliases ?? []), ...(x.nameVariants ?? []).map(v => v.name)].filter(Boolean)
    if (kind === 'cooking') aliases.push(String(x.productId))
    const slots = kind === 'cooking' ? recipeOptions(x) : undefined
    const marketRank = kind === 'creatures' ? marketRanks.creatures.get(x.id)
      : ['crops', 'flowers', 'other'].includes(kind) ? marketRanks.items.get(x.codexId ?? x.id) : undefined
    if (friend) aliases.push(friend.birthday, '偏爱', ...friend.like.map(g => g.name), ...friend.likeTags)
    rows.push({ kind, friend, targets: x.targets, section, id, key: `${kind}:${id}`, name: x.name, icon, slots, info: info.length ? info : ['暂无来源'], extra: extra || undefined,
      stamina: kind === 'cooking' ? prices.stamina[id] : undefined, qualityRank: validQualityRank(x.qualityRank ?? marketRank),
      ...(kind === 'creatures' && { creature: creatureDetails(x) }),
      ...(kind === 'cooking' && { productId: x.productId }),
      ...(kind === 'crops' && { fruitId: x.codexId, seedId: x.seedId }),
      max: markLimit(kind, x),
      initials: syllables.map(s => s[0]).join(''), spelling: syllables.join(''), words: aliases.join(' ').toLowerCase() })
  }
}
if (new Set(rows.map(x => x.key)).size !== rows.length) throw Error('图鉴主键重复')

const furnitureAliases = orderAtlas(rows, read)
for (const row of rows) if (Object.hasOwn(furnitureAliases, row.key)) row.max = 0

// Only reproducible, packaged assets go into the generated Vite public directory.
const icons = new Set([...rows, ...marketItems].map(item => item.icon).filter(Boolean))
const brand = ['brand-wordmark-v3-280.webp', 'hyg-favicon-48.webp', 'official-cursor-1.webp', 'coin.webp']
const manifest = read('icons')
const assets = [...icons, ...brand.map(file => `/brand/${file}`)]
if (assets.length !== Object.keys(manifest).length) throw Error('离线资源清单与条目数量不一致')
const publicDir = join(output, 'public')
rmSync(publicDir, { recursive: true, force: true })
for (const folder of ['icons', 'brand']) mkdirSync(join(publicDir, folder), { recursive: true })
for (const path of assets) {
  if (!Object.hasOwn(manifest, path) || (icons.has(path) && !/^\/icons\/[0-9a-f]{64}\.webp$/.test(path))) {
    throw Error(`无效离线资源路径 ${path}`)
  }
  const bytes = readFileSync(join(root, 'public', path))
  if (bytes.toString('ascii', 8, 12) !== 'WEBP' || (icons.has(path) &&
      path !== `/icons/${createHash('sha256').update(bytes).digest('hex')}.webp`)) throw Error(`损坏的图标 ${path}`)
  writeFileSync(join(publicDir, path), bytes)
}
for (const name of ['paper-texture-0.svg', 'paper-texture-1.svg']) {
  copyFileSync(join(root, 'public/brand', name), join(publicDir, 'brand', name))
}
copyFileSync(join(root, 'theme.css'), join(output, 'theme.css'))
// 手账启动校验只需星级上限与别名。按分类组织，省去重复的键前缀。
const limits = {}
const categoryAliases = []
for (const { kind, id, key, max, info } of rows) {
  ;(limits[kind] ??= {})[id] = max
  if (kind === 'furniture' && furnitureAliases[key] && furnitureAliases[key] !== key &&
    info.every(line => ['家具与装饰', '家具与装饰 · 家具', '家具'].includes(line))) categoryAliases.push(key)
}
// 备份里的拾光收藏使用果实、花材或采集物 ID，本机植物沿用植株键。
const codexAliases = {}
for (const kind of ['crops', 'flowers', 'other']) {
  for (const { id, codexId } of extras[kind]) {
    if (!limits[kind][id]) continue
    const alias = codexId ?? id
    if (Object.hasOwn(codexAliases, alias)) throw Error(`重复的拾光收藏编号 ${alias}`)
    codexAliases[alias] = `${kind}:${id}`
  }
}
writeFileSync(join(output, 'journal.json'), JSON.stringify({ limits, furnitureAliases, categoryAliases, codexAliases }))
// 识别按原顺序保留所有候选，不能按名称去重。
// 「竹子」等材料和植物同名，保留分区以便按截图所属图鉴区分。
writeFileSync(join(output, 'recognition.json'), JSON.stringify(rows.map(({ key, name, section }) =>
  section === 'plants' ? [key, name, section] : [key, name])))
writeFileSync(join(output,'market.json'),JSON.stringify(market))
writeFileSync(join(output,'items.json'),JSON.stringify({ rows, rules, furnitureAliases, cookingBonuses: prices.bonuses }))
console.log(`离线索引 ${rows.length} 条，含图标 ${rows.filter(x=>x.icon).length} 条，市场 ${marketItems.length} 条，去重图标 ${icons.size} 张`)
