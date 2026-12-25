<template>
  <div class="stack gap-xs">
    <div class="split">
      <span class="muted">{{ t('dashboard.heatmapTitle') }}</span>
      <span class="muted">{{ t('dashboard.heatmapSummary', { posts: totalPosts, chars: totalChars }) }}</span>
    </div>
    <div
      class="heatmap-strip"
      role="list"
      :aria-label="t('dashboard.heatmapTitle')"
    >
      <div
        v-for="day in normalizedDays"
        :key="day.date"
        class="heatmap-cell"
        :class="levelClass(day.posts)"
        role="listitem"
        :title="`${day.date} · ${day.posts} / ${day.chars}`"
      />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

export type ActivityDay = {
  date: string
  posts: number
  chars: number
}

const props = defineProps<{
  days?: ActivityDay[]
}>()

const { t } = useI18n()

const normalizedDays = computed<ActivityDay[]>(() => {
  if (Array.isArray(props.days) && props.days.length > 0) {
    return props.days.slice(-30)
  }
  return []
})

const totalPosts = computed(() => normalizedDays.value.reduce((acc, d) => acc + Number(d.posts || 0), 0))
const totalChars = computed(() => normalizedDays.value.reduce((acc, d) => acc + Number(d.chars || 0), 0))

function levelClass(posts: number): string {
  if (posts <= 0) return 'lvl-0'
  if (posts === 1) return 'lvl-1'
  if (posts === 2) return 'lvl-2'
  return 'lvl-3'
}
</script>
