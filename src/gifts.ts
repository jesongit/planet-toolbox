import type { Item } from './model'

type Friend = NonNullable<Item['friend']>
export type Gift = Friend['like'][number]

export function indexGifts(items: Item[], seedIcon: string) {
  const byName = new Map<string, Item[]>()
  for (const item of items) {
    if (item.friend || item.targets) continue
    const group = byName.get(item.name) ?? []
    group.push(item)
    byName.set(item.name, group)
  }
  // 种子没有单独的收集条目，沿用成熟植株的生长链，不加入识别词库。
  const chain = byName.get('迎客松')?.find(x => x.id === '50366')?.info.find(x => x.startsWith('迎客松种子 →'))
  if (chain && !byName.has('迎客松种子')) byName.set('迎客松种子', [{
    id: '50367', key: 'other:50367', name: '迎客松种子', kind: 'other', max: 0,
    icon: seedIcon, info: ['环境植物 · 树木种子', chain],
  }])
  return ({ id, name }: Gift) => {
    const matches = byName.get(name) ?? []
    // 菜肴和服饰的礼物编号与图鉴编号不同，仅在名称唯一时回退。
    return matches.find(item => item.id === String(id)) ?? (matches.length === 1 ? matches[0] : undefined)
  }
}
