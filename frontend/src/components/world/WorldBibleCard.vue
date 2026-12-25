<template>
  <div class="panel panel-pad stack">
    <div class="split">
      <div>
        <h2>{{ state.volume?.title || '—' }}</h2>
        <p class="muted mt-xs m-0">
          {{ t('world.episodeProgress', { cur: state.volume?.episodes_in_volume || 0, max: state.volume?.target_episodes || 18 }) }}
          · {{ state.persona_arc?.arc_stage || '' }}
        </p>
      </div>
      <div class="button-row">
        <span class="tag tag-success">{{ phaseLabel(state.volume?.phase) }}</span>
        <span class="tag">{{ state.dm_model_override ? t('world.dmOverrideBadge', { m: state.dm_model_override }) : t('world.dmReuseBadge') }}</span>
        <span
          v-if="state.zero_modern_words"
          class="tag tag-success"
        >{{ t('world.zeroModernBadge') }}</span>
      </div>
    </div>

    <div class="card-row">
      <div class="metric">
        <div class="muted">
          {{ t('world.arcFatigue') }}
        </div>
        <strong>{{ Number(state.persona_arc?.emotional_fatigue || 0).toFixed(1) }} / 10</strong>
      </div>
      <div class="metric">
        <div class="muted">
          {{ t('world.arcSuspicion') }}
        </div>
        <strong>{{ Number(state.persona_arc?.suspicion_of_court || 0).toFixed(1) }} / 10</strong>
      </div>
      <div class="metric">
        <div class="muted">
          {{ t('world.arcAttachment') }}
        </div>
        <strong>{{ Number(state.persona_arc?.protective_attachment || 0).toFixed(1) }} / 10</strong>
      </div>
      <div class="metric">
        <div class="muted">
          {{ t('world.restDaysLabel') }}
        </div>
        <strong>{{ Number(state.rest_days_remaining || 0) }}</strong>
      </div>
    </div>

    <!-- Story rest quick control -->
    <div class="button-row">
      <input
        v-model.number="restDays"
        type="number"
        min="0"
        max="5"
        class="select-compact"
        :aria-label="t('world.restDaysLabel')"
      >
      <input
        v-model.trim="restReason"
        class="flex-1 min-w-200"
        maxlength="80"
        :placeholder="t('world.restReasonPlaceholder')"
      >
      <button
        class="btn ghost btn-small"
        type="button"
        :disabled="busy"
        @click="saveRest"
      >
        {{ t('world.saveRest') }}
      </button>
    </div>

    <details class="panel panel-pad world-bible-fold">
      <summary>
        <strong>{{ t('world.openSecretBible') }}</strong>
      </summary>
      <div class="stack mt-md">
        <div>
          <div class="muted">
            {{ t('world.hiddenTruth') }}
          </div>
          <p class="mt-xs m-0 leading-relaxed">
            {{ state.volume?.hidden_truth }}
          </p>
        </div>
        <div>
          <div class="muted">
            {{ t('world.antagonistScheme') }}
          </div>
          <p class="mt-xs m-0 leading-relaxed">
            {{ state.volume?.antagonist_scheme }}
          </p>
        </div>
        <div v-if="(state.npc_agendas || []).length">
          <div class="muted">
            {{ t('world.npcAgendas') }}
          </div>
          <div class="list mt-sm">
            <div
              v-for="ag in state.npc_agendas"
              :key="ag.name"
              class="list-item"
            >
              <strong>{{ ag.name }}</strong>
              <div class="muted">
                {{ t('world.apparent') }}：{{ ag.apparent_stance }} ｜ {{ t('world.hidden') }}：{{ ag.hidden_agenda }}
              </div>
            </div>
          </div>
        </div>
      </div>
    </details>

    <div v-if="(state.volume?.clue_cards || []).length">
      <div class="section-title">
        {{ t('world.clueCards') }}
      </div>
      <div class="world-clue-grid mt-sm">
        <div
          v-for="card in state.volume.clue_cards"
          :key="card.id"
          class="list-item stack"
        >
          <div class="split">
            <strong>{{ card.label }}</strong>
            <span
              class="tag"
              :class="clueClass(card.status)"
            >{{ clueLabel(card.status) }}</span>
          </div>
          <div class="muted">
            {{ card.surface_hint }}
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../../api'
import { useToastStore } from '../../stores/toast'
import { describeError } from '../../utils/errors'

const props = defineProps<{
  state: Record<string, any>
}>()
const emit = defineEmits<{ changed: [] }>()

const { t } = useI18n()
const toast = useToastStore()

const busy = ref(false)
const restDays = ref<number>(Number(props.state?.rest_days_remaining || 0))
const restReason = ref('')

watch(
  () => props.state?.rest_days_remaining,
  (v) => {
    restDays.value = Number(v || 0)
  },
)

function phaseLabel(phase?: string) {
  const map: Record<string, string> = {
    opening: t('world.phaseOpening'),
    rising: t('world.phaseRising'),
    twist: t('world.phaseTwist'),
    climax: t('world.phaseClimax'),
  }
  return (phase && map[phase]) || phase || '—'
}

function clueLabel(status?: string) {
  const map: Record<string, string> = {
    unplanted: t('world.clueUnplanted'),
    planted: t('world.cluePlanted'),
    misread: t('world.clueMisread'),
    revealed: t('world.clueRevealed'),
  }
  return (status && map[status]) || status || '—'
}

function clueClass(status?: string) {
  if (status === 'revealed') return 'tag-success'
  if (status === 'misread') return 'tag-danger'
  if (status === 'planted') return 'tag-warning'
  return ''
}

async function saveRest() {
  if (busy.value) return
  busy.value = true
  try {
    await unwrap(api.post('/world/rest', { days: Math.max(0, Math.min(5, Number(restDays.value || 0))), reason: restReason.value }))
    toast.success(t('toast.saved'))
    restReason.value = ''
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  } finally {
    busy.value = false
  }
}
</script>
