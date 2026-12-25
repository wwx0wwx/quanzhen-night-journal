<template>
  <section class="stack">
    <AppLoading
      v-if="isLoading"
      :title="t('world.loadingTitle')"
      :description="t('world.loadingDesc')"
    />

    <AppError
      v-else-if="loadError"
      :title="t('world.loadError')"
      :message="loadError"
      :action-label="t('common.retry')"
      @retry="load"
    />

    <template v-else-if="state">
      <div class="page-header">
        <div>
          <h1>{{ t('world.panelTitle') }}</h1>
          <p>{{ t('world.pageSubtitle') }}</p>
        </div>
        <div class="page-header-actions button-row">
          <button
            class="btn ghost btn-small"
            type="button"
            :disabled="busy"
            @click="load"
          >
            {{ t('common.refresh') }}
          </button>
          <button
            class="btn primary btn-small"
            type="button"
            :disabled="busy"
            @click="syncProbe"
          >
            {{ busy ? t('common.busy') : t('world.syncProbe') }}
          </button>
          <RouterLink
            class="btn ghost btn-small"
            to="/admin/settings"
          >
            {{ t('nav.settings') }}
          </RouterLink>
        </div>
      </div>

      <!-- Row 1: Volume & Secret DM Bible -->
      <div class="panel panel-pad stack">
        <div class="split">
          <div>
            <h2>{{ state.volume?.title || '—' }}</h2>
            <p
              class="muted"
              style="margin: 4px 0 0"
            >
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
              {{ t('world.marginaliaShort') }}
            </div>
            <strong>{{ (state.recent_marginalia || []).length }}</strong>
          </div>
        </div>

        <details class="panel panel-pad world-bible-fold">
          <summary>
            <strong>{{ t('world.openSecretBible') }}</strong>
          </summary>
          <div
            class="stack"
            style="margin-top: 12px"
          >
            <div>
              <div class="muted">
                {{ t('world.hiddenTruth') }}
              </div>
              <p style="margin: 4px 0 0; line-height: 1.7">
                {{ state.volume?.hidden_truth }}
              </p>
            </div>
            <div>
              <div class="muted">
                {{ t('world.antagonistScheme') }}
              </div>
              <p style="margin: 4px 0 0; line-height: 1.7">
                {{ state.volume?.antagonist_scheme }}
              </p>
            </div>
            <div v-if="(state.npc_agendas || []).length">
              <div class="muted">
                {{ t('world.npcAgendas') }}
              </div>
              <div
                class="list"
                style="margin-top: 6px"
              >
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
          <div
            class="world-clue-grid"
            style="margin-top: 8px"
          >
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

      <!-- Row 2: Cast a Stone -->
      <div class="panel panel-pad stack">
        <div class="section-title">
          {{ t('world.injectTitle') }}
        </div>
        <div class="button-row world-inject-row">
          <select v-model="stoneForm.kind">
            <option value="secret_edict">
              {{ t('world.kindEdict') }}
            </option>
            <option value="street_rumor">
              {{ t('world.kindRumor') }}
            </option>
            <option value="anonymous_note">
              {{ t('world.kindNote') }}
            </option>
          </select>
          <select v-model="stoneForm.circuit">
            <option value="">
              {{ t('world.allCircuits') }}
            </option>
            <option
              v-for="c in CIRCUIT_OPTIONS"
              :key="c"
              :value="c"
            >
              {{ c }}
            </option>
          </select>
          <input
            v-model.trim="stoneForm.content"
            style="flex: 1; min-width: 240px"
            maxlength="120"
            :placeholder="t('world.injectPlaceholder')"
          >
          <button
            class="btn primary"
            type="button"
            :disabled="busy || !stoneForm.content"
            @click="injectStone"
          >
            {{ t('world.injectSubmit') }}
          </button>
        </div>
      </div>

      <!-- Row 3: Outpost Book -->
      <div class="panel panel-pad stack">
        <div class="split">
          <div class="section-title">
            {{ t('world.outpostBookTitle') }}
          </div>
          <span class="muted">
            {{ state.outposts?.last_sync_at ? formatDateTimeWithRelative(state.outposts.last_sync_at) : t('world.neverSynced') }}
          </span>
        </div>

        <div class="card-row">
          <div class="metric">
            <div class="muted">
              {{ t('world.outpostsOnline') }}
            </div>
            <strong>{{ state.outposts?.online || 0 }} / {{ state.outposts?.total || 0 }}</strong>
          </div>
          <div class="metric">
            <div class="muted">
              {{ t('world.outpostsSilent') }}
            </div>
            <strong>{{ state.outposts?.silent || 0 }}</strong>
          </div>
          <div class="metric">
            <div class="muted">
              {{ t('world.outpostsExpiring') }}
            </div>
            <strong>{{ state.outposts?.expiring_soon || 0 }}</strong>
          </div>
          <div class="metric">
            <div class="muted">
              {{ t('world.outpostsDecommissioned') }}
            </div>
            <strong>{{ state.outposts?.decommissioned || 0 }}</strong>
          </div>
        </div>

        <div
          v-if="circuitEntries.length"
          class="button-row"
        >
          <span
            v-for="[name, count] in circuitEntries"
            :key="name"
            class="tag"
          >{{ name }} · {{ count }}</span>
        </div>

        <div>
          <div class="muted">
            {{ t('world.recentSignals') }}
          </div>
          <AppEmpty
            v-if="!(state.outposts?.recent_events || []).length"
            inline
            :title="t('world.noEventsTitle')"
            :description="t('world.noEventsDesc')"
          />
          <div
            v-else
            class="list"
            style="margin-top: 6px"
          >
            <div
              v-for="ev in state.outposts.recent_events"
              :key="ev.id"
              class="list-item"
            >
              <div class="split">
                <span>{{ ev.wuxia_signal }}</span>
                <div class="button-row">
                  <span class="tag">{{ ev.circuit || ev.codename }}</span>
                  <span
                    class="tag"
                    :class="ev.consumed_post_id ? 'tag-success' : 'tag-warning'"
                  >{{ ev.consumed_post_id ? t('world.eventConsumed') : t('world.eventPending') }}</span>
                </div>
              </div>
            </div>
          </div>
        </div>

        <details
          v-if="(state.notable_outposts || []).length"
          class="panel panel-pad world-bible-fold"
        >
          <summary>
            <strong>{{ t('world.notableOutposts', { n: state.notable_outposts.length }) }}</strong>
          </summary>
          <div
            class="world-clue-grid"
            style="margin-top: 10px"
          >
            <div
              v-for="node in state.notable_outposts"
              :key="node.node_id"
              class="list-item stack"
            >
              <div class="split">
                <strong>{{ node.codename }}</strong>
                <span
                  class="tag"
                  :class="outpostClass(node.status)"
                >{{ outpostLabel(node.status) }}</span>
              </div>
              <div class="muted">
                {{ node.circuit }}
                <template v-if="node.last_expires_in !== null && node.last_expires_in !== undefined">
                  · {{ t('world.daysLeft', { n: node.last_expires_in }) }}
                </template>
              </div>
              <div class="muted">
                {{ node.keeper_note }}
              </div>
            </div>
          </div>
        </details>
      </div>

      <!-- Row 4: Inventory / Threads & Marginalia / Active Facts -->
      <div class="grid two">
        <div class="panel panel-pad stack">
          <div class="section-title">
            {{ t('world.inventoryTitle') }}
          </div>
          <div class="list">
            <div
              v-for="item in state.ledger?.physical_state?.inventory || []"
              :key="item.name"
              class="list-item"
            >
              <div class="split">
                <strong>{{ item.name }}<span v-if="item.quantity !== null && item.quantity !== undefined"> ×{{ item.quantity }}</span></strong>
                <span class="tag">{{ item.status }}</span>
              </div>
              <div class="muted">
                {{ item.condition }} · {{ item.origin_note }}
              </div>
            </div>
          </div>

          <div v-if="(state.ledger?.physical_state?.body_marks || []).length">
            <div class="muted">
              {{ t('world.bodyMarks') }}
            </div>
            <div
              class="button-row"
              style="margin-top: 6px"
            >
              <span
                v-for="m in state.ledger.physical_state.body_marks"
                :key="m.area + m.detail"
                class="tag"
              >{{ m.area }}：{{ m.detail }}</span>
            </div>
          </div>

          <div class="section-title">
            {{ t('world.activeThreads') }}
          </div>
          <div class="list">
            <div
              v-for="th in state.ledger?.active_threads || []"
              :key="th.id"
              class="list-item"
            >
              <div class="split">
                <strong>{{ th.title }}</strong>
                <span class="tag">{{ th.touches }}</span>
              </div>
              <div class="muted">
                {{ th.summary }}
              </div>
            </div>
          </div>
        </div>

        <div class="panel panel-pad stack">
          <div class="section-title">
            {{ t('world.marginaliaTitle') }}
          </div>
          <AppEmpty
            v-if="!(state.recent_marginalia || []).length"
            inline
            :title="t('world.noMarginaliaTitle')"
            :description="t('world.noMarginaliaDesc')"
          />
          <div
            v-else
            class="list"
          >
            <div
              v-for="m in state.recent_marginalia"
              :key="m.id"
              class="list-item stack"
            >
              <div class="split">
                <strong>{{ m.inscribed_date }}</strong>
                <RouterLink :to="`/admin/posts/${m.target_post_id}`">
                  #{{ m.target_post_id }}
                </RouterLink>
              </div>
              <div>{{ m.note }}</div>
            </div>
          </div>

          <div class="section-title">
            {{ t('world.activeFacts') }}（{{ state.active_facts_count || 0 }}）
          </div>
          <AppEmpty
            v-if="!(state.active_facts || []).length"
            inline
            :title="t('world.noFactsTitle')"
            :description="t('world.noFactsDesc')"
          />
          <div
            v-else
            class="list"
          >
            <div
              v-for="fact in state.active_facts"
              :key="fact.id"
              class="list-item stack"
            >
              <div class="split">
                <strong>{{ fact.subject }}</strong>
                <span class="tag">《{{ fact.source_post_title }}》</span>
              </div>
              <div class="muted">
                {{ fact.claim }}
              </div>
            </div>
          </div>
        </div>
      </div>
    </template>
  </section>
</template>

<script setup>
import { computed, onMounted, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../api'
import AppEmpty from '../components/AppEmpty.vue'
import AppError from '../components/AppError.vue'
import AppLoading from '../components/AppLoading.vue'
import { useToastStore } from '../stores/toast'
import { describeError } from '../utils/errors'
import { formatDateTimeWithRelative } from '../utils/time'

const CIRCUIT_OPTIONS = ['京畿九坊', '东海泊道', '西域商道', '关外朔漠', '南疆瘴道']

const { t } = useI18n()
const toast = useToastStore()

const state = ref(null)
const isLoading = ref(true)
const loadError = ref('')
const busy = ref(false)
const stoneForm = reactive({ kind: 'secret_edict', circuit: '', content: '' })

const circuitEntries = computed(() => Object.entries(state.value?.outposts?.circuits || {}))

function phaseLabel(phase) {
  const map = {
    opening: t('world.phaseOpening'),
    rising: t('world.phaseRising'),
    twist: t('world.phaseTwist'),
    climax: t('world.phaseClimax'),
  }
  return map[phase] || phase || '—'
}

function clueLabel(status) {
  const map = {
    unplanted: t('world.clueUnplanted'),
    planted: t('world.cluePlanted'),
    misread: t('world.clueMisread'),
    revealed: t('world.clueRevealed'),
  }
  return map[status] || status || '—'
}

function clueClass(status) {
  if (status === 'revealed') return 'tag-success'
  if (status === 'misread') return 'tag-danger'
  if (status === 'planted') return 'tag-warning'
  return ''
}

function outpostLabel(status) {
  if (status === 'decommissioned') return t('world.outpostsDecommissioned')
  if (status === 'silent') return t('world.outpostsSilent')
  return t('world.statusOnline')
}

function outpostClass(status) {
  if (status === 'decommissioned') return 'tag-danger'
  if (status === 'silent') return 'tag-warning'
  return 'tag-success'
}

async function load() {
  if (!state.value) isLoading.value = true
  loadError.value = ''
  try {
    state.value = await unwrap(api.get('/world/state'))
  } catch (error) {
    loadError.value = describeError(error, t('world.loadError'))
  } finally {
    isLoading.value = false
  }
}

async function syncProbe() {
  if (busy.value) return
  busy.value = true
  try {
    const rep = await unwrap(api.post('/world/probe/sync'))
    toast.success(t('world.syncSuccess', { total: rep?.total_nodes || 0, events: rep?.emitted_events || 0 }))
    await load()
  } catch (error) {
    toast.error(describeError(error))
  } finally {
    busy.value = false
  }
}

async function injectStone() {
  if (busy.value || !stoneForm.content) return
  busy.value = true
  try {
    await unwrap(
      api.post('/world/inject', {
        kind: stoneForm.kind,
        circuit: stoneForm.circuit || undefined,
        content: stoneForm.content,
      }),
    )
    stoneForm.content = ''
    toast.success(t('world.injectSuccess'))
    await load()
  } catch (error) {
    toast.error(describeError(error))
  } finally {
    busy.value = false
  }
}

onMounted(load)
</script>

<style scoped>
.world-bible-fold {
  background: var(--panel-soft);
}

.world-bible-fold summary {
  cursor: pointer;
}

.world-clue-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(230px, 1fr));
  gap: 10px;
}

.world-inject-row select {
  max-width: 150px;
}
</style>
