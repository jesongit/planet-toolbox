<script setup lang="ts">
import type { Item } from '../catalog-core'
defineProps<{item:Item; prefix?:string; secondary?:boolean}>()
</script>

<template>
  <span class="copy" :class="{ creature: item.kind === 'creatures' }">
    <strong><em v-if="prefix">{{ prefix }}</em>{{ secondary ? '' : item.name }}<span v-if="item.friend?.birthday" class="birthday">生日 {{ item.friend.birthday }}</span></strong>
    <template v-if="item.creature">
      <em v-if="item.creature.region">{{ item.creature.region }}</em>
      <small v-if="item.creature.source">{{ item.creature.source }}</small>
      <small v-if="item.creature.limits" class="extra">{{ item.creature.limits }}</small>
    </template>
    <template v-else-if="!item.friend">
      <small>{{ item.kind === 'cooking' ? item.info[0].split(' · ')[0] : item.info[0] }}</small>
      <small v-if="item.extra && !item.targets && !item.slots?.length" class="extra">{{ item.extra }}</small>
    </template>
  </span>
</template>
