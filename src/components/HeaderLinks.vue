<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'

const props = defineProps<{ native: boolean }>()
const emit = defineEmits<{ notify: [message: string] }>()
const links = [
  { site: 'toolbox', label: '星笺工具箱官网', url: 'https://xjtools.pid.im/' },
  { site: 'xingjian', label: '星布谷星笺', url: 'https://xbgd.pid.im/' },
  { site: 'qqGroup', label: '加入 QQ 群', url: 'https://qm.qq.com/q/daa2LltuqQ' },
] as const

async function openWebsite({ site, url }: typeof links[number]) {
  try {
    if (props.native) await invoke('open_website', { site })
    else window.open(url, '_blank', 'noopener,noreferrer')
  } catch {
    emit('notify', `无法打开浏览器，请访问 ${url}`)
  }
}
</script>

<template>
  <button v-for="link in links" :key="link.site" type="button" class="soft website"
    :title="link.label" :aria-label="link.label" @click="openWebsite(link)">
    <svg v-if="link.site === 'toolbox'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 7V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
      <rect x="2" y="7" width="20" height="14" rx="3" fill="var(--blue-soft)" />
      <path d="M2 13h20" /><rect x="10" y="11" width="4" height="5" rx="1" fill="var(--yellow)" />
    </svg>
    <svg v-else-if="link.site === 'xingjian'" viewBox="0 0 24 24" fill="none" stroke="var(--green-dark)" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M12 6H5a3 3 0 0 0-3 3v8a3 3 0 0 0 3 3h14a3 3 0 0 0 3-3v-6" fill="var(--green-soft)" />
      <path d="m3 8 8 6a1.7 1.7 0 0 0 2 0l3-2" />
      <path d="m18 1 1.6 3.9L23 6.5l-3.4 1.6L18 12l-1.6-3.9L13 6.5l3.4-1.6Z" stroke="var(--gold)" stroke-width="1.1" fill="var(--yellow)" />
    </svg>
    <svg v-else viewBox="0 0 24 24" aria-hidden="true">
      <path fill="#ffae17" d="M12 19c-2-1-8 0-8 2s6 2 8 1c2 1 8 1 8-1s-6-3-8-2" />
      <path fill="#243444" d="M5 10C5 4 8 1 12 1s7 3 7 9c3 4 4 11 .5 7C18 23 6 23 4.5 17 1 21 2 14 5 10" />
      <g fill="white">
        <ellipse cx="12" cy="15" rx="5.5" ry="5.3" />
        <ellipse cx="10" cy="6.6" rx="1.5" ry="2.2" /><ellipse cx="14" cy="6.6" rx="1.5" ry="2.2" />
      </g>
      <path stroke="#243444" stroke-width="1.3" stroke-linecap="round" d="M10.5 6.5v.7m3-.7v.7" />
      <ellipse cx="12" cy="9.3" rx="4" ry="1.3" fill="#ffae17" />
      <path fill="#ef4444" d="M5 10q7 3 14 0l.7 2.6q-5 1.8-10 1v3H7v-3.5l-2.7-.5Z" />
    </svg>
  </button>
</template>
