<template>
  <section class="stack">
    <AppLoading
      v-if="isLoading"
      :title="t('settings.loadingTitle')"
      :description="t('settings.loadingDesc')"
    />

    <AppError
      v-else-if="loadError"
      :title="t('settings.loadError')"
      :message="loadError"
      :action-label="t('common.retry')"
      @retry="load"
    />

    <template v-else>
      <div class="hero settings-hero">
        <div>
          <h1>{{ t('settings.title') }}</h1>
          <p>{{ t('settings.subtitle') }}</p>
        </div>
        <div class="settings-toolbar">
          <div class="button-row">
            <button
              class="btn ghost btn-small"
              type="button"
              :class="{ active: simpleMode }"
              @click="simpleMode = true"
            >
              {{ t('settings.modeBasic') }}
            </button>
            <button
              class="btn ghost btn-small"
              type="button"
              :class="{ active: !simpleMode }"
              @click="simpleMode = false"
            >
              {{ t('settings.modeAll') }}
            </button>
          </div>
          <label class="field min-w-200">
            <span>{{ t('settings.searchFields') }}</span>
            <input
              v-model.trim="fieldQuery"
              :placeholder="t('settings.searchFields')"
            >
          </label>

          <div class="button-row">
            <button
              class="btn primary"
              :disabled="isBusy || !isDirty"
              @click="save"
            >
              {{ isSaving ? t('settings.saving') : t('settings.save') }}
            </button>
          </div>
          <div class="button-row">
            <span
              class="tag"
              :class="isDirty ? 'tag-warning' : 'tag-success'"
            >
              {{ isDirty ? t('settings.dirty') : t('settings.synced') }}
            </span>
          </div>
        </div>
      </div>

      <div
        v-if="saveError || saveSuccess || testError || testSuccess || isDirty"
        class="stack"
      >
        <div
          v-if="saveError"
          class="status-banner error"
        >
          {{ saveError }}
        </div>
        <div
          v-if="testError"
          class="status-banner error"
        >
          {{ testError }}
        </div>
        <div
          v-if="saveSuccess"
          class="status-banner success"
        >
          {{ saveSuccess }}
        </div>
        <div
          v-if="testSuccess"
          class="status-banner success"
        >
          {{ testSuccess }}
        </div>
        <div
          v-if="isDirty"
          class="status-banner warning"
        >
          {{ t('settings.dirtyBanner') }}
        </div>
      </div>

      <AppEmpty
        v-if="!translatedSections.length"
        :title="t('settings.emptyTitle')"
        :description="t('settings.emptyDesc')"
      />

      <template v-else>
        <div class="panel panel-pad config-summary-card settings-summary-card">
          <div class="settings-section-head">
            <div>
              <h2>{{ t('settings.canPublish') }}</h2>
              <p class="muted">
                {{ t('settings.canPublishHint') }}
              </p>
            </div>
            <div class="button-row">
              <span
                class="tag"
                :class="configConclusion.className"
              >{{ configConclusion.label }}</span>
            </div>
          </div>

          <div class="card-row">
            <div class="metric">
              <div class="muted">
                {{ t('settings.statusCurrent') }}
              </div>
              <strong>{{ configConclusion.label }}</strong>
              <div class="muted">
                {{ configConclusion.description }}
              </div>
            </div>
            <div class="metric">
              <div class="muted">
                {{ t('settings.llmAccess') }}
              </div>
              <strong>{{ llmReady ? t('settings.configured') : t('settings.notConfigured') }}</strong>
              <div class="muted">
                {{ llmReady ? t('settings.llmReadyDesc') : t('settings.llmMissingDesc') }}
              </div>
            </div>
            <div class="metric">
              <div class="muted">
                {{ t('settings.memorySearch') }}
              </div>
              <strong>{{ embeddingReady ? t('settings.configured') : t('settings.notConfigured') }}</strong>
              <div class="muted">
                {{ embeddingReady ? t('settings.embeddingReadyDesc') : t('settings.embeddingMissingDesc') }}
              </div>
            </div>
            <div class="metric">
              <div class="muted">
                {{ t('settings.autoWriting') }}
              </div>
              <strong>{{ automationReady ? t('settings.enabled') : t('settings.disabled') }}</strong>
              <div class="muted">
                {{ automationReady ? t('settings.automationReadyDesc') : t('settings.automationMissingDesc') }}
              </div>
            </div>
          </div>
        </div>

        <SecurityCard />

        <div
          class="tabs-bar"
          role="tablist"
        >
          <button
            v-for="tab in categoryTabs"
            :key="tab.id"
            class="btn ghost btn-small"
            :class="{ active: activeTab === tab.id }"
            type="button"
            role="tab"
            :aria-selected="activeTab === tab.id"
            @click="activeTab = tab.id"
          >
            {{ tab.label }}
          </button>
        </div>

        <SettingsSection
          v-for="section in translatedSections"
          :key="section.id"
          :disabled="isBusy"
          :section="section"
          :values="formValues"
          @update="updateField"
        >
          <template #actions="{ section: currentSection }">
            <button
              v-if="currentSection.id === 'llm'"
              class="btn ghost btn-small"
              :disabled="isBusy"
              type="button"
              @click="testLLM"
            >
              {{ isTestingLLM ? t('common.busy') : t('settings.testLlm') }}
            </button>
            <button
              v-if="currentSection.id === 'embedding'"
              class="btn ghost btn-small"
              :disabled="isBusy"
              type="button"
              @click="testEmbedding"
            >
              {{ isTestingEmbedding ? t('common.busy') : t('settings.testEmbed') }}
            </button>
            <button
              v-if="currentSection.id === 'world'"
              class="btn ghost btn-small"
              :disabled="isBusy"
              type="button"
              @click="testDM"
            >
              {{ isTestingDM ? t('common.busy') : t('settings.testDm') }}
            </button>
          </template>
        </SettingsSection>

        <div
          v-if="isDirty"
          class="sticky-save-bar"
        >
          <span>{{ t('settings.dirtyCount', { n: changedCount }) }}</span>
          <div class="button-row">
            <button
              class="btn ghost btn-small"
              type="button"
              :disabled="isSaving"
              @click="revertChanges"
            >
              {{ t('settings.revert') }}
            </button>
            <button
              class="btn primary btn-small"
              type="button"
              :disabled="isBusy"
              @click="save"
            >
              {{ isSaving ? t('settings.saving') : t('settings.save') }}
            </button>
          </div>
        </div>
      </template>
    </template>
  </section>
</template>

<script setup>
import { computed, onMounted, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onBeforeRouteLeave } from 'vue-router'

import { api, unwrap } from '../api'
import AppEmpty from '../components/AppEmpty.vue'
import AppError from '../components/AppError.vue'
import AppLoading from '../components/AppLoading.vue'
import SecurityCard from '../components/settings/SecurityCard.vue'
import SettingsSection from '../components/settings/SettingsSection.vue'
import { confirmAction } from '../composables/useConfirm'
import { settingFields, settingsSections } from '../config/settingsSchema'
import { translateField } from '../utils/i18nField'
import { useToastStore } from '../stores/toast'
import { describeError } from '../utils/errors'

const { t } = useI18n()

const toast = useToastStore()
const simpleMode = ref(true)
const fieldQuery = ref('')
const activeTab = ref('all')

const BASIC_SECTION_IDS = new Set(['site', 'panel', 'llm', 'embedding', 'world', 'schedule', 'backup', 'quality'])

const TAB_GROUPS = {
  site: new Set(['site', 'panel', 'hugo', 'backup']),
  models: new Set(['llm', 'embedding', 'world']),
  quality: new Set(['schedule', 'budget', 'qa', 'quality', 'anti_perfection', 'sensory']),
  notify: new Set(['webhook', 'notify']),
}

const categoryTabs = computed(() => [
  { id: 'all', label: t('settings.tabAll') },
  { id: 'site', label: t('settings.tabSite') },
  { id: 'models', label: t('settings.tabModels') },
  { id: 'quality', label: t('settings.tabQuality') },
  { id: 'notify', label: t('settings.tabNotify') },
])

const translatedSections = computed(() => {
  const q = fieldQuery.value.trim().toLowerCase()
  const tabSet = activeTab.value !== 'all' ? TAB_GROUPS[activeTab.value] : null
  return settingsSections
    .filter((section) => {
      if (tabSet) return tabSet.has(section.id)
      return simpleMode.value ? BASIC_SECTION_IDS.has(section.id) : true
    })
    .map((section) => {
      const base = `settingsSchema.sections.${section.id}`
      const titleKey = `${base}.title`
      const descKey = `${base}.description`
      const fields = section.fields
        .map((field) => translateField(field))
        .filter((field) => {
          if (!q) return true
          const hay = `${field.label || ''} ${field.key} ${field.help || ''}`.toLowerCase()
          return hay.includes(q)
        })
      return {
        ...section,
        title: t(titleKey) !== titleKey ? t(titleKey) : section.title,
        description: t(descKey) !== descKey ? t(descKey) : section.description,
        fields,
      }
    })
    .filter((section) => section.fields.length > 0)
})



const formValues = reactive({})
const fieldMeta = reactive({})

const isLoading = ref(true)
const loadError = ref('')
const isSaving = ref(false)
const saveError = ref('')
const saveSuccess = ref('')
const isTestingLLM = ref(false)
const isTestingEmbedding = ref(false)
const isTestingDM = ref(false)
const testError = ref('')
const testSuccess = ref('')
const initialSnapshot = ref('{}')
const hasLoaded = ref(false)

const changedCount = computed(() => (hasLoaded.value ? buildItems().length : 0))
const isDirty = computed(() => hasLoaded.value && createSnapshot() !== initialSnapshot.value)
const isBusy = computed(
  () => isSaving.value || isTestingLLM.value || isTestingEmbedding.value || isTestingDM.value,
)
const llmReady = computed(() => hasValue('llm.base_url') && hasValue('llm.model_id') && hasSecretValue('llm.api_key'))
const embeddingReady = computed(
  () => hasValue('embedding.base_url') && hasValue('embedding.model_id') && hasSecretValue('embedding.api_key'),
)
const automationReady = computed(
  () =>
    Number(formValues['schedule.days_per_cycle'] || 0) > 0 &&
    Number(formValues['schedule.posts_per_cycle'] || 0) > 0 &&
    isClockValue(formValues['schedule.publish_time']),
)
const configConclusion = computed(() => {
  if (!hasValue('site.title') || !llmReady.value) {
    return {
      label: t('settings.unavailable'),
      description: t('settings.unavailableDesc'),
      className: 'tag-danger',
    }
  }
  if (!automationReady.value) {
    return {
      label: t('settings.manualOnly'),
      description: t('settings.manualOnlyDesc'),
      className: 'tag-warning',
    }
  }
  if (!embeddingReady.value) {
    return {
      label: t('settings.limited'),
      description: t('settings.limitedDesc'),
      className: 'tag-warning',
    }
  }
  return {
    label: t('settings.ready'),
    description: t('settings.readyDesc'),
    className: 'tag-success',
  }
})

function hasValue(key) {
  return String(formValues[key] ?? '').trim() !== ''
}

function hasSecretValue(key) {
  const value = String(formValues[key] ?? '').trim()
  return value !== ''
}

function isClockValue(value) {
  return /^\d{2}:\d{2}$/.test(String(value || '').trim())
}

function inferCategory(key) {
  const prefix = key.split('.')[0]
  const categoryMap = {
    site: 'site',
    panel: 'panel',
    llm: 'llm',
    embedding: 'embedding',
    schedule: 'schedule',
    budget: 'budget',
    qa: 'qa',
    webhook: 'webhook',
    notify: 'notify',
    anti_perfection: 'anti_perfection',
    sensory: 'sensory',
    hugo: 'hugo',
    backup: 'backup',
    world: 'world',
  }
  return categoryMap[prefix] || 'general'
}

function normalizeValue(field, rawValue) {
  const effective =
    (rawValue === undefined || rawValue === null) && Object.prototype.hasOwnProperty.call(field, 'defaultValue')
      ? field.defaultValue
      : rawValue
  if (field.type === 'boolean') {
    const value = String(effective ?? '')
      .trim()
      .toLowerCase()
    return ['1', 'true', 'yes', 'on'].includes(value)
  }
  return effective ?? ''
}

function serializeValue(field, value) {
  if (field.type === 'boolean') {
    return value ? '1' : '0'
  }
  if (value === null || value === undefined) {
    return ''
  }
  return String(value)
}

function createSnapshot() {
  const snapshot = {}
  for (const field of settingFields) {
    snapshot[field.key] = serializeValue(field, formValues[field.key])
  }
  return JSON.stringify(snapshot)
}

function buildItems() {
  const initialValues = JSON.parse(initialSnapshot.value || '{}')
  return settingFields
    .filter((field) => serializeValue(field, formValues[field.key]) !== (initialValues[field.key] ?? ''))
    .map((field) => ({
      key: field.key,
      value: serializeValue(field, formValues[field.key]),
      category: fieldMeta[field.key]?.category || inferCategory(field.key),
      encrypted: Boolean(fieldMeta[field.key]?.encrypted),
    }))
}

function buildProviderPayload(prefix) {
  return {
    base_url: serializeValue({ type: 'url' }, formValues[`${prefix}.base_url`]),
    api_key: serializeValue({ type: 'secret' }, formValues[`${prefix}.api_key`]),
    model_id: serializeValue({ type: 'text' }, formValues[`${prefix}.model_id`]),
  }
}

function resetTransientMessages() {
  saveError.value = ''
  saveSuccess.value = ''
  testError.value = ''
  testSuccess.value = ''
}

function broadcastPanelConfig() {
  if (typeof window === 'undefined') return
  window.dispatchEvent(
    new CustomEvent('admin-config-updated', {
      detail: {
        'site.title': serializeValue({ type: 'text' }, formValues['site.title']),
        'panel.title': serializeValue({ type: 'text' }, formValues['panel.title']),
        'panel.status_text': serializeValue({ type: 'text' }, formValues['panel.status_text']),
      },
    }),
  )
}

function updateField(key, value) {
  formValues[key] = value
  saveError.value = ''
  saveSuccess.value = ''
}

function revertChanges() {
  const initial = JSON.parse(initialSnapshot.value || '{}')
  for (const field of settingFields) {
    formValues[field.key] = normalizeValue(field, initial[field.key])
  }
  saveError.value = ''
  saveSuccess.value = ''
}

async function load() {
  isLoading.value = true
  loadError.value = ''

  try {
    const configData = await unwrap(api.get('/config'))

    for (const field of settingFields) {
      formValues[field.key] = normalizeValue(field, configData[field.key]?.value)
      fieldMeta[field.key] = {
        category: configData[field.key]?.category || inferCategory(field.key),
        encrypted: configData[field.key]?.encrypted ?? field.type === 'secret',
      }
    }

    initialSnapshot.value = createSnapshot()
    hasLoaded.value = true
  } catch (error) {
    loadError.value = describeError(error, t('settings.loadFailed'))
  } finally {
    isLoading.value = false
  }
}

async function save() {
  if (!isDirty.value || isSaving.value) return

  saveError.value = ''
  saveSuccess.value = ''

  isSaving.value = true
  try {
    const items = buildItems()
    if (!items.length) {
      initialSnapshot.value = createSnapshot()
      saveSuccess.value = t('settings.noChanges')
      return
    }
    const result = await unwrap(api.put('/config', { items }))
    initialSnapshot.value = createSnapshot()
    broadcastPanelConfig()
    toast.success(t('toast.saved'))
    saveSuccess.value = result.site_runtime?.reason || t('settings.savedFallback')
  } catch (error) {
    saveError.value = describeError(error, t('settings.saveFailed'))
  } finally {
    isSaving.value = false
  }
}

async function testLLM() {
  if (isTestingLLM.value) return

  testError.value = ''
  testSuccess.value = ''

  isTestingLLM.value = true
  try {
    const data = await unwrap(api.post('/config/test-llm', buildProviderPayload('llm')))
    testSuccess.value = t('settings.llmTestPass', { reply: data.reply || 'ok' })
  } catch (error) {
    testError.value = describeError(error, t('settings.llmTestFail'))
  } finally {
    isTestingLLM.value = false
  }
}

async function testEmbedding() {
  if (isTestingEmbedding.value) return

  testError.value = ''
  testSuccess.value = ''

  isTestingEmbedding.value = true
  try {
    const data = await unwrap(api.post('/config/test-embedding', buildProviderPayload('embedding')))
    testSuccess.value = t('settings.embedTestPass', { dim: data.dimensions })
  } catch (error) {
    testError.value = describeError(error, t('settings.embedTestFail'))
  } finally {
    isTestingEmbedding.value = false
  }
}

async function testDM() {
  if (isTestingDM.value) return

  testError.value = ''
  testSuccess.value = ''

  const payload = {
    base_url: serializeValue({ type: 'url' }, formValues['world.dm_base_url']),
    api_key: serializeValue({ type: 'secret' }, formValues['world.dm_api_key']),
    model_id: serializeValue({ type: 'text' }, formValues['world.dm_model_id']),
  }
  if (!payload.base_url && !payload.api_key && !payload.model_id) {
    testSuccess.value = t('world.dmReuseMain')
    return
  }

  isTestingDM.value = true
  try {
    const data = await unwrap(api.post('/config/test-llm', payload))
    testSuccess.value = t('world.dmTestPass', { reply: data.reply || 'ok' })
  } catch (error) {
    testError.value = describeError(error, t('world.dmTestFail'))
  } finally {
    isTestingDM.value = false
  }
}

onMounted(async () => {
  resetTransientMessages()
  await load()
})

onBeforeRouteLeave(async () => {
  if (isDirty.value) {
    return confirmAction({
      title: t('common.unsavedTitle'),
      message: t('common.unsavedLeave'),
      danger: true,
    })
  }
})
</script>

<style scoped>
.settings-summary-card {
  background: var(--panel);
}
</style>
