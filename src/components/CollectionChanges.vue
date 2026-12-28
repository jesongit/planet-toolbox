<script setup lang="ts">
import { extraLabels, type ExtraComparison } from '../collection-extras'
import { collectionNames } from '../runtime-data'

defineProps<{ data: ExtraComparison; bot?: boolean }>()
</script>

<template>
  <p v-if="data.score !== undefined" :class="{ loss:data.previousScore !== undefined && data.score < data.previousScore }">
    万象收藏值　
    <template v-if="data.scoreChanged">{{ data.previousScore ?? '未记录' }} → </template>{{ data.score }}
  </p>
  <p v-else>{{ bot ? '本机没有实测收藏值，保留 Bot 原记录' : '本次未读到收藏值，保留原记录' }}</p>
  <p v-if="data.outfitChanged">服饰统计范围　{{ data.previousSize || '未记录' }} → {{ data.outfitSize }} 项{{ data.previousSize === data.outfitSize ? '（编号变化）' : '' }}</p>
  <details v-for="row in data.changes" :key="row.group">
    <summary>{{ extraLabels[row.group] }}　{{ row.from }} → {{ row.to }}（新增 {{ row.added.length }}）</summary>
    <p>{{ row.added.map(id => collectionNames.get(row.group + ':' + id) || '#' + id).join('、') }}</p>
  </details>
  <p v-if="!bot && !data.outfitSize">服饰范围未核实，保留原统计范围</p>
  <p v-if="!bot && data.missing.length">{{ data.missing.join('、') }}未返回解锁项，保留原记录</p>
</template>

<style scoped>
p, details { margin:6px 0; overflow-wrap:anywhere; line-height:1.55 }
summary { cursor:pointer; color:var(--ink-2) }
.loss { color:var(--coral-ink); font-weight:700 }
</style>
