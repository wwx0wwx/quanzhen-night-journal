<template>
  <div
    class="qr-box"
    v-html="svgHtml"
  />
</template>

<script setup lang="ts">
import DOMPurify from 'dompurify'
import QRCode from 'qrcode'
import { ref, watch } from 'vue'

const props = defineProps<{
  value: string
}>()

const svgHtml = ref('')

async function render(val: string) {
  if (!val || !val.trim()) {
    svgHtml.value = ''
    return
  }
  try {
    const raw = await QRCode.toString(val.trim(), {
      type: 'svg',
      margin: 1,
      width: 176,
    })
    svgHtml.value = DOMPurify.sanitize(raw, { USE_PROFILES: { svg: true, svgFilters: true } })
  } catch {
    svgHtml.value = ''
  }
}

watch(() => props.value, render, { immediate: true })
</script>
