import { decodeTemplates, recognize, inspectUnlock } from './capture.ts'
import { recognizeShopListing } from './shop-listing.ts'
import { decodeCooking } from './proficiency.ts'
import type { items as candidates } from './recognition-items.ts'
import templateUrl from './capture-templates.bin?url'
import cookingUrl from './proficiency.bin?url'

function loader<T>(url: string, decode: (data: ArrayBuffer) => T, message: string) {
  let loading: Promise<T> | undefined
  return () => loading ??= fetch(url).then(async response => {
    if (!response.ok) throw Error(message)
    return decode(await response.arrayBuffer())
  }).catch(error => {
    loading = undefined
    throw error
  })
}

const atlas = loader(templateUrl, decodeTemplates, '无法读取本地图鉴模板')
const recipes = loader(cookingUrl, decodeCooking, '无法读取本地熟练度模板')

export async function scan(items: typeof candidates, frame?: ArrayBuffer, auto = true) {
  if (!frame) { await atlas(); return }
  if (auto) return inspectUnlock(frame, await atlas(), items)
  const shop = recognizeShopListing(frame)
  if (shop) return shop
  const [templates, cooking] = await Promise.all([atlas(), recipes()])
  return recognize(frame, templates, items, cooking)
}
