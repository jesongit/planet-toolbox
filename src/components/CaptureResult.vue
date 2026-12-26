<script setup lang="ts">
import { computed } from 'vue'
import { captureParts } from '../capture'

const props = defineProps<{ text: string; toast?: boolean }>()
const lines = computed(() => props.text.split('\n').map(captureParts))
</script>

<template>
  <span v-for="([before, added, after], i) in lines" :key="i" class="capture-line"
    :class="{ toastLine: toast, heading: toast && !i && !before.startsWith('已录入') }">{{ before }}<strong v-if="added">{{ added }}</strong>{{ after }}</span>
</template>

<style scoped>
.capture-line { display: block; text-align: left; }
.toastLine { white-space: normal; }
.toastLine:first-child { margin-bottom: 3px; }
.heading, strong { font-weight: 700; }
</style>
