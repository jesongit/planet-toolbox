// 420×600 为设计尺寸。等比例拖动时整体等比缩放，单边拉伸仍允许多展示行或列。
export function contentScale(width: number, height: number) {
  const factor = Math.sqrt(width / 420 * (height / 600))
  return Math.max(0.85, Math.min(factor, width / 380, height / 375, 2))
}
