import catalog from "../data/consignment-catalog.ts";

export const DEFAULT_CONSIGNMENT_CATEGORY = "作物果实";
export const CONSIGNMENT_CARDS_PER_PAGE = 12;

export type ConsignmentStars = 1 | 2 | 3;
export type ConsignmentSizeTag = "min" | "max";

export interface ConsignmentItem {
  readonly id: number;
  readonly name: string;
  readonly kind: "item" | "creature";
  readonly category: string;
  readonly icon: string | null;
  readonly basePrice: number;
  readonly qualityRank?: number;
  readonly quantityMax: number;
  readonly stars: readonly ConsignmentStars[];
  readonly size: { readonly min: number; readonly max: number; readonly unit: string } | null;
  readonly shiny: boolean;
}

export interface ConsignmentInput {
  itemId: number;
  quantityMin: number;
  quantityMax: number;
  priceMin: number;
  priceMax: number;
  stars: ConsignmentStars | null;
  size: number | null;
  sizeTag: ConsignmentSizeTag | null;
  shiny: boolean;
  xianyuPrice: number | null;
  xianyuUrl: string | null;
}

type PriceRange = { min: number; max: number };
type ConsignmentValidation =
  | { ok: true; value: ConsignmentInput; item: ConsignmentItem; priceRange: PriceRange }
  | { ok: false; error: string; field?: keyof ConsignmentInput };

export const consignmentDataRevision = catalog.dataRevision;
export const consignmentCatalog: readonly ConsignmentItem[] = catalog.items as ConsignmentItem[];

const itemsById = new Map(consignmentCatalog.map((item) => [item.id, item]));

export function getConsignmentItem(id: number): ConsignmentItem | undefined {
  return itemsById.get(id);
}

export function canPublishConsignment(item: ConsignmentItem): boolean {
  return item.category !== "创想卡" && item.category !== "新春福袋用";
}

export function getConsignmentPriceRange(basePrice: number, stars: ConsignmentStars | null = 1): PriceRange {
  let price = basePrice;
  if (stars === 2) price = Math.floor(basePrice * 11 / 10);
  // 加 4 再除以 10，使尾数 .5 时仍取较小的整数。
  if (stars === 3) price = Math.floor((basePrice * 13 + 4) / 10);
  return { min: Math.ceil(price / 2), max: Math.floor(price * 3 / 2) };
}

export function getConsignmentQuantityMax(item: ConsignmentItem, _stars?: ConsignmentStars | null): number {
  return item.quantityMax;
}

export function getConsignmentSizeTag(item: ConsignmentItem, size: number | null): ConsignmentSizeTag | null {
  if (!item.size || size === null || item.size.min === item.size.max) return null;
  if (size === item.size.min) return "min";
  if (size === item.size.max) return "max";
  return null;
}

function isInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value);
}

export function extractXianyuUrl(text: string): string | null {
  const candidates = /(?:^|[\s"'“”‘’<>()\[\]（）【】「」『』《》，。！？；、：])(https:\/\/m\.tb\.cn\/h\.[^\s"'“”‘’<>()\[\]（）【】「」『』《》，。！？；、：]+)/g;
  const shortLink = /^\/h\.[A-Za-z0-9_-]+(?:\?(.+))?$/;
  const queryParameter = /^[A-Za-z0-9_-]+=(?:[A-Za-z0-9._~+-]|%[A-Fa-f0-9]{2})+$/;
  const origin = "https://m.tb.cn";
  for (const [, candidate] of text.matchAll(candidates)) {
    const match = shortLink.exec(candidate.slice(origin.length));
    if (!match || (match[1] && !match[1].split("&").every((parameter) => queryParameter.test(parameter)))) continue;
    const url = new URL(candidate);
    if (url.origin === origin) return url.href;
  }
  return null;
}

export function validateConsignment(input: unknown): ConsignmentValidation {
  if (typeof input !== "object" || input === null || Array.isArray(input)) {
    return { ok: false, error: "寄售商品格式无效。" };
  }
  const raw = input as Record<string, unknown>;
  const item = isInteger(raw.itemId) ? getConsignmentItem(raw.itemId) : undefined;
  if (!item || !canPublishConsignment(item)) return { ok: false, field: "itemId", error: "请选择可寄售的商品。" };

  const stars = raw.stars ?? null;
  if (stars !== null && (!(stars === 1 || stars === 2 || stars === 3) || !item.stars.includes(stars))) {
    return { ok: false, field: "stars", error: "该商品不支持所选星级。" };
  }
  const shiny = raw.shiny ?? false;
  if (typeof shiny !== "boolean" || (shiny && !item.shiny)) {
    return { ok: false, field: "shiny", error: "该商品不支持所选焕彩状态。" };
  }
  const size = raw.size ?? null;
  if (item.size && size === null) return { ok: false, field: "size", error: "请填写该生物的体长。" };
  if (size !== null) {
    const bounds = item.size;
    if (!bounds) return { ok: false, field: "size", error: "该商品没有可填写的体长。" };
    if (typeof size !== "number" || !Number.isFinite(size) || Number(size.toFixed(2)) !== size ||
        size < bounds.min || size > bounds.max) {
      return { ok: false, field: "size", error: `体长须在 ${bounds.min}–${bounds.max} ${bounds.unit} 之间，最多两位小数。` };
    }
  }

  const { priceMin, priceMax, quantityMin, quantityMax } = raw;
  const quantityLimit = getConsignmentQuantityMax(item, stars);
  if (!isInteger(quantityMin) || quantityMin < 1 || quantityMin > quantityLimit) {
    return { ok: false, field: "quantityMin", error: `数量须为 1–${quantityLimit} 之间的整数。` };
  }
  if (quantityMax !== quantityMin) {
    return { ok: false, field: "quantityMax", error: "请选择一个寄售数量。" };
  }
  const priceRange = getConsignmentPriceRange(item.basePrice, stars);
  if (!isInteger(priceMin) || priceMin < priceRange.min || priceMin > priceRange.max) {
    return { ok: false, field: "priceMin", error: `单价须为 ${priceRange.min}–${priceRange.max} 之间的整数。` };
  }
  if (priceMax !== priceMin) {
    return { ok: false, field: "priceMax", error: "请选择一个寄售单价。" };
  }
  const xianyuPrice = raw.xianyuPrice ?? null;
  if (xianyuPrice !== null && (!isInteger(xianyuPrice) || xianyuPrice < 1 || xianyuPrice > 999)) {
    return { ok: false, field: "xianyuPrice", error: "闲鱼价格须为 1–999 之间的整数。" };
  }
  const xianyuText = raw.xianyuUrl ?? null;
  const xianyuUrl = typeof xianyuText === "string" ? extractXianyuUrl(xianyuText) : null;
  if (xianyuText !== null && xianyuUrl === null) {
    return { ok: false, field: "xianyuUrl", error: "请填写有效的闲鱼分享短链接。" };
  }
  if (xianyuPrice === null && xianyuUrl !== null) {
    return { ok: false, field: "xianyuPrice", error: "请填写闲鱼价格。" };
  }
  if (xianyuPrice !== null && xianyuUrl === null) {
    return { ok: false, field: "xianyuUrl", error: "请填写闲鱼分享短链接。" };
  }

  return {
    ok: true,
    value: { itemId: item.id, quantityMin, quantityMax, priceMin, priceMax, stars, size,
      sizeTag: getConsignmentSizeTag(item, size), shiny, xianyuPrice, xianyuUrl },
    item,
    priceRange,
  };
}
