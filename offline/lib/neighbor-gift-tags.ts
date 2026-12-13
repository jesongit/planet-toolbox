interface GiftTags {
  likeTags: string[];
  dislikeTags: string[];
}

// 国服 D1774107 的送礼配置 ed-439 字段 4，通过 GameplayTag 与 TagUIData 解析标签名称。
export const neighborGiftTags: Partial<Record<number, GiftTags>> = {
  1010: { likeTags: ["农牧装饰", "绿色", "红色", "肥料", "竹制", "神秘菜肴"], dislikeTags: ["黑色", "塑料"] },
  1009: { likeTags: ["甲虫", "黄色", "街道装饰", "运动", "木制"], dislikeTags: ["水生生物", "古典"] },
  1011: { likeTags: ["红色", "橙色", "浪漫", "藤草", "含海鲜", "烧烤", "头部饰品"], dislikeTags: ["甲虫", "金属"] },
  11: { likeTags: ["黑色", "白色", "含水果", "拖鞋"], dislikeTags: ["辣椒"] },
  1013: { likeTags: ["烧烤", "棕色", "藤草"], dislikeTags: ["浴缸", "饮品"] },
  1017: { likeTags: ["彩色", "炖菜", "木制", "眼镜"], dislikeTags: ["玻璃"] },
  1018: { likeTags: ["毛线", "木制", "绿色", "树生水果", "农牧装饰", "含水果"], dislikeTags: ["学术用品"] },
  12: { likeTags: ["玩偶", "蓝色", "白色", "连衣裙", "含番茄", "鲜花"], dislikeTags: ["金属", "海岸生物", "含海鲜"] },
  1008: { likeTags: ["绿色", "石制", "青色", "荤菜", "冰箱"], dislikeTags: ["素菜", "古典", "塑料"] },
  1019: { likeTags: ["白色", "黑色", "甜点", "浴缸", "水景"], dislikeTags: ["荤菜"] },
};
