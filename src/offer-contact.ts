import { ref } from 'vue'
import type { Item } from './catalog-core.ts'

export type OfferContact = { label: '星空码' | 'UID'; value: string }

export function canVisit(code: string) {
  return /^[A-Za-z0-9]{8}$/.test(code)
}

export function useOfferContact(actions: {
  copy: (text: string) => Promise<void>
  remember: (item: Item) => void
  account?: () => object | undefined
  visit: (code: string) => Promise<void>
  notify: (text: string) => void
  local: (text: string) => void
}) {
  // 所有报价共用，切换报价或搜索结果也不能在拜访过程中覆盖剪贴板。
  const contactBusy = ref(false)
  async function copyContact(item: Item, { label, value }: OfferContact) {
    if (contactBusy.value || !value) return
    const account = actions.account?.()
    contactBusy.value = true
    try {
      try {
        await actions.copy(value)
      } catch {
        actions.notify(`复制失败，${label} ${value}`)
        return
      }
      if (account === actions.account?.()) actions.remember(item)
      if (label !== '星空码' || !canVisit(value)) {
        actions.notify(`已复制${label}`)
        return
      }
      // 游戏内提示由原生端负责，工具箱仅在窗口内显示结果。
      try {
        await actions.visit(value)
        actions.local('已复制星空码，已点击拜访')
      } catch (error) {
        actions.local(`已复制星空码，${String(error || '拜访失败')}`)
      }
    } finally {
      contactBusy.value = false
    }
  }
  return { contactBusy, copyContact }
}
