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

      <WorldBibleCard
        :state="state"
        @changed="load"
      />

      <!-- Cast a Stone -->
      <div class="panel panel-pad stack">
        <div class="section-title">
          {{ t('world.injectTitle') }}
        </div>
        <div class="button-row">
          <select
            v-model="stoneForm.kind"
            class="select-compact"
          >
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
          <select
            v-model="stoneForm.circuit"
            class="select-compact"
          >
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
            class="flex-1 min-w-200"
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

      <WorldOutpostsCard
        :state="state"
        @changed="load"
      />

      <WorldLedgerCard
        :state="state"
        @changed="load"
      />
    </template>
  </section>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../api'
import AppError from '../components/AppError.vue'
import AppLoading from '../components/AppLoading.vue'
import WorldBibleCard from '../components/world/WorldBibleCard.vue'
import WorldLedgerCard from '../components/world/WorldLedgerCard.vue'
import WorldOutpostsCard from '../components/world/WorldOutpostsCard.vue'
import { useToastStore } from '../stores/toast'
import { describeError } from '../utils/errors'

const CIRCUIT_OPTIONS = ['京畿九坊', '东海泊道', '西域商道', '关外朔漠', '南疆瘴道']

const { t } = useI18n()
const toast = useToastStore()

const state = ref<Record<string, any> | null>(null)
const isLoading = ref(true)
const loadError = ref('')
const busy = ref(false)
const stoneForm = reactive({ kind: 'secret_edict', circuit: '', content: '' })

async function load() {
  if (!state.value) isLoading.value = true
  loadError.value = ''
  try {
    state.value = await unwrap<Record<string, any>>(api.get('/world/state'))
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
    const rep = await unwrap<{ total_nodes?: number; emitted_events?: number }>(api.post('/world/probe/sync'))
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

onMounted(() => {
  void load()
})
</script>
