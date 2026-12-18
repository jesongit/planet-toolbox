// 显示顺序与网站图鉴保持一致。套组以外的新增条目按 ID 排在同类末尾。
const creatureSuites = [
  94007, 94004, 94009, 94003, 94001, 94005, 94006, 94010, 94011,
  94022, 94024, 94023, 94020, 94018, 94019, 94021, 94025,
  94016, 94014, 94012, 94013, 94015, 94017,
]
const furniture = ['起居', '功能家具', '硬装', '装饰物', '绿植', '户外布设', '其他']
const appearance = ['连体装', '上装', '下装', '袜子', '鞋子', '饰品', '头发', '眉毛', '眼睛', '工具']
const rank = (list, key) => list.includes(key) ? list.indexOf(key) : list.length
const byId = (a, b) => a.id - b.id

function category(kind, { tag2 = '', tag, group, category }) {
  const primary = tag2.split(',')[0]
  if (kind === 'furniture') {
    return rank(furniture, furniture.includes(primary) ? primary : group === '地板与墙面' ? '硬装' : '其他')
  }
  if (['发型', '发型解锁卡'].includes(primary)) return rank(appearance, '头发')
  if (['眼睛解锁卡', '瞳色解锁卡'].includes(primary)) return rank(appearance, '眼睛')
  if (primary === '面饰' || ['饰品手持', '头饰帽饰'].includes(category)) return rank(appearance, '饰品')
  if (category === '工具皮肤') return rank(appearance, '工具')
  return rank(appearance, tag === '眉毛' ? tag : primary)
}

export function orderCatalog(groups, files, official) {
  const entries = new Map(files['collection/entries.json'].map(x => [x.id, x]))
  for (const kind of ['creatures', 'cooking', 'crops', 'flowers', 'other', 'furniture', 'appearance']) {
    const source = ['furniture', 'appearance'].includes(kind)
      ? new Map(files[`items/${kind}.json`].map(x => [x.id, x])) : null
    const keys = groups[kind].map(row => {
      const record = official.get(row.key)
      const entry = entries.get(record?.entryId ?? (source ? Number(row.id) : undefined))
      if (record && !entry) throw Error(`缺少图鉴收录条目 ${row.key}`)
      const suite = entry?.suiteEntryId
      const keys = [Number(!record)]
      if (source) {
        const item = source.get(Number(row.id))
        keys.push(category(kind, item))
        if (kind === 'furniture') keys.push(-Number(!!entry?.activityReference), item.tag2?.split(',')[1] ?? '')
        // 尚未正式收录的活动物件没有积分，按照相同图鉴分类内的品质排列。
        const quality = entry?.activityReference ? item.qualityRank : 0
        keys.push(-(record?.points ?? (entry?.category === kind ? (quality ?? 0) : -1)))
      } else if (kind === 'creatures') keys.push(rank(creatureSuites, suite))
      else if (kind !== 'other') keys.push(suite ?? Infinity)
      return { row, keys }
    })
    keys.sort((a, b) => {
      for (let i = 0; i < a.keys.length; i++) {
        if (a.keys[i] !== b.keys[i]) return a.keys[i] < b.keys[i] ? -1 : 1
      }
      return byId(a.row, b.row)
    })
    groups[kind] = keys.map(x => x.row)
  }
  groups.neighbors.sort((a, b) => Number(!a.friend.like.length) - Number(!b.friend.like.length) || byId(a, b))
  return Object.values(groups).flat()
}

// 只有同名且唯一正式收录的家具可承接旧版别名。两件不同图案的家具不合并。
export function furnitureAliases(items, official) {
  const names = new Map()
  for (const item of items) {
    if (!official.has(`furniture:${item.id}`)) continue
    names.set(item.name, names.has(item.name) ? null : item)
  }
  const aliases = {}
  for (const item of items) {
    const main = names.get(item.name)
    if (!main || main.id === item.id) continue
    if (item.image ? item.image !== main.image : !item.en || item.en !== main.en) continue
    aliases[`furniture:${item.id}`] = `furniture:${main.id}`
  }
  return aliases
}
