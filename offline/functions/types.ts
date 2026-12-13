/** 玩家身份（接口字段名，对外输出） */
export interface Publisher {
  nick: string;
  starCode: string;
  uid: string;
}

export interface CropPriceEntry {
  cropId: number;
  price: number;
}

/** 列表接口里的报价，包含该「发布人 × 作物」的举报数和点赞数。 */
export interface CropPriceEntryWithReports extends CropPriceEntry {
  updatedAt: number;
  reports: number;
  likes: number;
}

export interface CropPost {
  id: string;
  period: string;
  createdAt: number;
  updatedAt: number;
  profile: Publisher;
  entries: CropPriceEntryWithReports[];
}

export type MarketChannel = "crops" | "shop";

export interface ShopItem {
  itemId: number;
  inside?: boolean;
}

/** 列表接口里的商品时间、举报数和点赞数，参考价由前端查目录。 */
export interface ShopItemWithReports extends ShopItem {
  updatedAt: number;
  reports: number;
  likes: number;
}

export interface ShopPost {
  id: string;
  period: string;
  createdAt: number;
  updatedAt: number;
  profile: Publisher;
  items: ShopItemWithReports[];
}

export interface ShopPage extends PeriodInfo {
  now: string;
  page: number;
  pageSize: number;
  matchedItems: number;
  itemIds: number[];
  posts: ShopPost[];
  totals: { posts: number; items: number };
}

/** 周期信息：period 为周期键，resetAt 为周期结束时间（ISO 字符串） */
export interface PeriodInfo {
  period: string;
  resetAt: string;
}
