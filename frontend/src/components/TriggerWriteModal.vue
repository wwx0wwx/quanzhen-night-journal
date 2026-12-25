<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="modal-backdrop"
      @click.self="close"
    >
      <div
        class="panel panel-pad stack modal-card"
        role="dialog"
        aria-modal="true"
      >
        <div class="split">
          <h2>{{ t('triggerModal.title') }}</h2>
          <button
            class="btn ghost btn-small"
            type="button"
            @click="close"
          >
            {{ t('common.cancel') }}
          </button>
        </div>
        <p class="muted m-0">
          {{ t('triggerModal.subtitle') }}
        </p>

        <label
          v-if="personas.length > 1"
          class="field"
        >
          <span>{{ t('triggerModal.persona') }}</span>
          <select v-model="selectedPersonaId">
            <option
              v-for="p in personas"
              :key="p.id"
              :value="p.id"
            >
              {{ p.name }}
            </option>
          </select>
        </label>

        <label class="field">
          <span>{{ t('triggerModal.hintLabel') }}</span>
          <textarea
            v-model.trim="hint"
            maxlength="160"
            :placeholder="t('triggerModal.hintPlaceholder')"
          />
        </label>

        <div class="button-row justify-end">
          <button
            class="btn ghost"
            type="button"
            :disabled="submitting"
            @click="close"
          >
            {{ t('common.cancel') }}
          </button>
          <button
            class="btn primary"
            type="button"
            :disabled="submitting"
            @click="submit"
          >
            {{ submitting ? t('common.submitting') : t('triggerModal.submit') }}
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'

import { api, unwrap } from '../api'
import { useToastStore } from '../stores/toast'
import { describeError } from '../utils/errors'

type PersonaLite = { id: number; name: string; is_default?: boolean }
type TaskResult = { id: number; status?: string }

const props = defineProps<{
  open: boolean
}>()

const emit = defineEmits<{
  close: []
  triggered: [TaskResult]
}>()

const { t } = useI18n()
const router = useRouter()
const toast = useToastStore()

const personas = ref<PersonaLite[]>([])
const selectedPersonaId = ref<number | undefined>(undefined)
const hint = ref('')
const submitting = ref(false)

watch(
  () => props.open,
  async (isOpen) => {
    if (!isOpen) return
    hint.value = ''
    try {
      const list = await unwrap<PersonaLite[]>(api.get('/personas'))
      if (Array.isArray(list)) {
        personas.value = list
        const def = list.find((p) => p.is_default) || list[0]
        selectedPersonaId.value = def?.id
      }
    } catch {
      personas.value = []
    }
  },
)

function close() {
  if (submitting.value) return
  emit('close')
}

async function submit() {
  if (submitting.value) return
  submitting.value = true
  try {
    const payload: Record<string, unknown> = {}
    if (selectedPersonaId.value) payload.persona_id = selectedPersonaId.value
    if (hint.value) payload.semantic_hint = hint.value
    const result = await unwrap<TaskResult>(api.post('/tasks/trigger', payload))
    toast.success(t('triggerModal.success', { id: result.id }))
    emit('triggered', result)
    emit('close')
    if (result?.id) {
      await router.push(`/admin/tasks/${result.id}`)
    }
  } catch (err) {
    toast.error(describeError(err, t('triggerModal.failed')))
  } finally {
    submitting.value = false
  }
}
</script>
