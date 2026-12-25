<template>
  <div
    v-if="hasReviewData"
    class="stack"
  >
    <div class="grid two">
      <!-- DM Director Card -->
      <div class="panel panel-pad stack">
        <div class="split">
          <div class="section-title">
            {{ t('taskReview.dmTitle') }}
          </div>
          <span
            v-if="ctx.narrative_form_label"
            class="tag"
          >{{ ctx.narrative_form_label }}</span>
        </div>
        <div
          v-if="ctx.volume_title"
          class="muted"
        >
          {{ ctx.volume_title }} · {{ t('taskReview.episodeN', { n: ctx.volume_episode ?? '-' }) }} · {{ ctx.opening_hook_label || ctx.opening_hook || '' }}
        </div>
        <div
          v-if="plan.new_event"
          class="status-banner info"
        >
          {{ plan.new_event }}
        </div>
        <div
          v-if="Array.isArray(plan.candidates) && plan.candidates.length"
          class="stack gap-xs"
        >
          <div class="muted">
            {{ t('taskReview.candidates') }}
          </div>
          <div
            v-for="(cand, idx) in plan.candidates"
            :key="idx"
            class="list-item"
            :class="{ 'candidate-chosen': Number(plan.chosen_index) === idx }"
          >
            <div class="split">
              <span>{{ cand }}</span>
              <span
                v-if="Number(plan.chosen_index) === idx"
                class="tag tag-success"
              >{{ t('taskReview.chosen') }}</span>
            </div>
          </div>
        </div>
        <div
          v-if="plan.misdirection_hint"
          class="muted"
        >
          <strong>{{ t('taskReview.misdirection') }}：</strong>{{ plan.misdirection_hint }}
        </div>
        <div
          v-if="Array.isArray(plan.used_world_event_ids) && plan.used_world_event_ids.length"
          class="button-row"
        >
          <span
            v-for="eid in plan.used_world_event_ids"
            :key="eid"
            class="tag tag-warning"
          >{{ t('taskReview.wovenEvent', { id: eid }) }}</span>
        </div>
      </div>

      <!-- Critic & QA Card -->
      <div class="panel panel-pad stack">
        <div class="section-title">
          {{ t('taskReview.qaCriticTitle') }}
        </div>
        <div class="button-row">
          <span
            v-for="check in qaChecks"
            :key="check.key"
            class="tag"
            :class="check.ok ? 'tag-success' : 'tag-danger'"
          >
            {{ check.label }} {{ check.ok ? '✓' : '✗' }}
          </span>
          <span
            v-if="qa.duplicate_score !== null && qa.duplicate_score !== undefined"
            class="tag"
          >
            {{ t('taskReview.dupScore') }} {{ Number(qa.duplicate_score).toFixed(3) }}
          </span>
        </div>

        <div
          v-if="criticReview"
          class="stack gap-xs"
        >
          <div class="muted">
            {{ t('taskReview.criticScores') }}
          </div>
          <div
            v-for="bar in criticBars"
            :key="bar.key"
            class="score-row"
          >
            <span class="score-label">{{ bar.label }}</span>
            <div class="score-bar">
              <div
                class="score-bar-fill"
                :style="{ width: `${Math.min(100, Math.max(0, bar.score * 10))}%` }"
              />
            </div>
            <strong>{{ bar.score }}</strong>
          </div>
          <div
            v-if="criticReview.revision_instruction"
            class="status-banner warning"
          >
            {{ criticReview.revision_instruction }}
          </div>
        </div>

        <div class="card-row">
          <div class="metric">
            <div class="muted">
              {{ t('taskReview.tokens') }}
            </div>
            <strong>{{ Number(trace?.tokens?.input || 0) }} / {{ Number(trace?.tokens?.output || 0) }}</strong>
          </div>
          <div class="metric">
            <div class="muted">
              {{ t('taskReview.cost') }}
            </div>
            <strong>\${{ Number(trace?.cost_estimate || 0).toFixed(4) }}</strong>
          </div>
        </div>
      </div>
    </div>

    <!-- Fact extraction summary -->
    <div
      v-if="extractedFact"
      class="panel panel-pad stack"
    >
      <div class="section-title">
        {{ t('taskReview.factTitle') }}
      </div>
      <div>{{ extractedFact.what_happened }}</div>
      <div class="button-row">
        <span
          v-if="extractedFact.location"
          class="tag"
        >{{ extractedFact.location }}</span>
        <span
          v-if="extractedFact.core_object"
          class="tag"
        >{{ extractedFact.core_object }}</span>
        <span
          v-for="ch in extractedFact.characters || []"
          :key="ch"
          class="tag"
        >{{ ch }}</span>
      </div>
      <div
        v-if="extractedFact.new_belief_claim?.claim"
        class="muted"
      >
        <strong>{{ t('taskReview.newBelief') }}：</strong>{{ extractedFact.new_belief_claim.subject }} — {{ extractedFact.new_belief_claim.claim }}
      </div>
    </div>

    <!-- Collapsible Rendered Prompt -->
    <details
      v-if="ctx.rendered_prompt"
      class="panel panel-pad trace-panel"
    >
      <summary class="trace-summary">
        <span class="section-title">{{ t('taskReview.renderedPrompt') }}</span>
        <span class="muted">{{ t('taskReview.renderedPromptHint') }}</span>
      </summary>
      <pre>{{ ctx.rendered_prompt }}</pre>
    </details>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

type TraceEvent = { stage?: string; detail?: Record<string, unknown> }
type TracePayload = {
  context_snapshot?: Record<string, unknown>
  qa_result?: Record<string, unknown>
  trace_events?: TraceEvent[]
  tokens?: { input?: number; output?: number }
  cost_estimate?: number
}

const props = defineProps<{
  trace?: TracePayload | null
}>()

const { t } = useI18n()

const ctx = computed<Record<string, any>>(() => (props.trace?.context_snapshot as Record<string, any>) || {})
const qa = computed<Record<string, any>>(() => (props.trace?.qa_result as Record<string, any>) || {})
const plan = computed<Record<string, any>>(() => (ctx.value?.episode_plan as Record<string, any>) || {})

const events = computed<TraceEvent[]>(() => (Array.isArray(props.trace?.trace_events) ? props.trace!.trace_events! : []))

const criticReview = computed<Record<string, any> | null>(() => {
  const ev = [...events.value].reverse().find((e) => e.stage === 'critic_completed')
  return (ev?.detail?.review as Record<string, any>) || null
})

const extractedFact = computed<Record<string, any> | null>(() => {
  const ev = [...events.value].reverse().find((e) => e.stage === 'fact_extract_completed')
  return (ev?.detail?.fact as Record<string, any>) || null
})

const qaChecks = computed(() =>
  [
    { key: 'length_ok', label: t('taskReview.qaLength') },
    { key: 'modern_ok', label: t('taskReview.qaModern') },
    { key: 'cliche_ok', label: t('taskReview.qaCliche') },
    { key: 'perspective_ok', label: t('taskReview.qaPerspective') },
    { key: 'format_ok', label: t('taskReview.qaFormat') },
    { key: 'title_ok', label: t('taskReview.qaTitle') },
    { key: 'opening_ok', label: t('taskReview.qaOpening') },
  ]
    .filter((item) => qa.value[item.key] !== undefined)
    .map((item) => ({ ...item, ok: Boolean(qa.value[item.key]) })),
)

const criticBars = computed(() => {
  const r = criticReview.value
  if (!r) return []
  return [
    { key: 'freshness', label: t('taskReview.freshness'), score: Number(r.freshness || 0) },
    { key: 'concreteness', label: t('taskReview.concreteness'), score: Number(r.concreteness || 0) },
    { key: 'voice', label: t('taskReview.voice'), score: Number(r.voice || 0) },
    { key: 'progression', label: t('taskReview.progression'), score: Number(r.progression || 0) },
  ]
})

const hasReviewData = computed(
  () => Object.keys(ctx.value).length > 0 || Object.keys(qa.value).length > 0 || Boolean(criticReview.value),
)
</script>
