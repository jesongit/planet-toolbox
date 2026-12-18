// 仅 Node 测试和 Vite 开发服务器读取，正式构建在解析这些依赖前替换本模块。
import items from '../../.catalog/items.json' with { type: 'json' }
import journal from '../../.catalog/journal.json' with { type: 'json' }
import recognition from '../../.catalog/recognition.json' with { type: 'json' }
import market from '../../.catalog/market.json' with { type: 'json' }
import atlas from '../../offline/islands/atlas.json' with { type: 'json' }

export default { items, journal, recognition, market, atlas }
