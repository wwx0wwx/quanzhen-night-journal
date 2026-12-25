<template>
  <section class="stack">
    <AppLoading
      v-if="isLoading"
      :title="t('tasks.loadingTitle')"
      :description="t('tasks.loadingDesc')"
    />

    <AppError
      v-else-if="loadError"
      :title="t('tasks.loadError')"
      :message="loadError"
      :action-label="t('common.retry')"
      @retry="load"
    />

    <template v-else>
      <div class="hero task-hero">
        <div>
          <h1>{{ t('taskDetail.title', { id: route.params.id }) }}</h1>
          <p>{{ t('taskDetail.subtitle') }}</p>
        </div>
        <div class="button-row">
          <button
            v-if="task.status === 'waiting_human_signoff'"
            class="btn primary"
            :disabled="actionBusy"
            :data-tooltip="t('taskDetail.tipApprove')"
            @click="approve"
          >
            {{ activeAction === 'approve' ? t('common.busy') : t('taskDetail.approve') }}
          </button>
          <button
            v-if="canAbort"
            class="btn ghost"
            :disabled="actionBusy"
            :data-tooltip="t('taskDetail.tipAbort')"
            @click="abort"
          >
            {{ activeAction === 'abort' ? t('common.busy') : t('taskDetail.abort') }}
          </button>
          <button
            v-if="isFailedOrCircuitOpen"
            class="btn ghost"
            :disabled="actionBusy"
            :data-tooltip="t('taskDetail.tipAck')"
            @click="dismiss"
          >
            {{ activeAction === 'dismiss' ? t('common.busy') : t('taskDetail.dismiss') }}
          </button>
          <button
            v-if="isFailedOrCircuitOpen"
            class="btn ghost"
            :disabled="actionBusy"
            :data-tooltip="t('taskDetail.tipRetry')"
            @click="retry"
          >
            {{ activeAction === 'retry' ? t('common.busy') : t('taskDetail.retry') }}
          </button>
        </div>
      </div>

      <div
        v-if="message"
        class="status-banner"
        :class="messageType"
      >
        {{ message }}
      </div>

      <div class="grid two">
        <TaskTimeline :status="task.status || 'queued'" />

        <div class="panel panel-pad stack task-summary-card">
          <div class="section-title">
            {{ t('taskDetail.summary') }}
          </div>
          <div class="button-row">
            <span
              class="tag"
              :class="getStatusClass('task', task.status)"
            >{{
              getStatusLabel('task', task.status)
            }}</span>
            <span
              v-if="showPublishDecision"
              class="tag"
              :class="getPublishDecisionClass(task)"
            >{{
              getPublishDecisionLabel(task)
            }}</span>
            <span
              v-if="task.error_code"
              class="tag tag-danger"
            >{{
              describeErrorCode(task.error_code) || task.error_code
            }}</span>
          </div>
          <dl class="meta-grid">
            <div>
              <dt>{{ t('taskDetail.source') }}</dt>
              <dd>{{ task.trigger_source || 'manual' }}</dd>
            </div>
            <div>
              <dt>{{ t('posts.persona') }}</dt>
              <dd>{{ task.persona_id ? `#${task.persona_id}` : '-' }}</dd>
            </div>
            <div>
              <dt>{{ t('taskDetail.post') }}</dt>
              <dd>
                <RouterLink
                  v-if="task.post_id"
                  :to="`/admin/posts/${task.post_id}`"
                >
                  #{{ task.post_id }}
                </RouterLink>
                <span v-else>-</span>
              </dd>
            </div>
            <div>
              <dt>{{ t('tasks.started') }}</dt>
              <dd>{{ formatDateTimeWithRelative(task.started_at) }}</dd>
            </div>
            <div>
              <dt>{{ t('tasks.finished') }}</dt>
              <dd>{{ formatDateTimeWithRelative(task.finished_at) }}</dd>
            </div>
            <div>
              <dt>{{ t('tasks.queueWait') }}</dt>
              <dd>{{ formatDurationMs(task.queue_wait_ms) }}</dd>
            </div>
          </dl>
          <div class="muted">
            {{ taskPrimaryMessage }}
          </div>
        </div>
      </div>

      <div
        v-if="task.error_message"
        class="status-banner error"
      >
        {{ task.error_message }}
      </div>

      <TaskReviewPanel :trace="task.trace" />

      <details class="panel panel-pad trace-panel">
        <summary class="trace-summary">
          <span class="section-title">Trace JSON</span>
          <span class="muted">{{ t('taskDetail.traceHint') }}</span>
        </summary>
        <pre>{{ traceText }}</pre>
      </details>
    </template>
  </section>
</template>

<script setup>
import { useI18n } from 'vue-i18n'
import { computed, onMounted, reactive, ref } from 'vue'
import { useRoute } from 'vue-router'
import { confirmAction } from '../composables/useConfirm'
const { t } = useI18n()

import { api, unwrap } from '../api'
import AppError from '../components/AppError.vue'
import AppLoading from '../components/AppLoading.vue'
import TaskReviewPanel from '../components/TaskReviewPanel.vue'
import TaskTimeline from '../components/TaskTimeline.vue'
import { usePolling } from '../composables/usePolling'
import { useToastStore } from '../stores/toast'
import { describeError, describeErrorCode } from '../utils/errors'
import {
  getPublishDecisionClass,
  getPublishDecisionDescription,
  getPublishDecisionLabel,
} from '../utils/publishDecision'
import { getStatusClass, getStatusDescription, getStatusLabel } from '../utils/statusMeta'
import { formatDateTimeWithRelative, formatDurationMs } from '../utils/time'

const route = useRoute()
const toast = useToastStore()
const task = reactive({})
const isLoading = ref(true)
const loadError = ref('')
const activeAction = ref('')
const message = ref('')
const messageType = ref('info')

const actionBusy = computed(() => !!activeAction.value)
const TERMINAL_STATES = ['published', 'failed', 'circuit_open', 'aborted', 'draft_saved']
const isFailedOrCircuitOpen = computed(() => ['failed', 'circuit_open'].includes(task.status) && !task.acknowledged_at)
const canAbort = computed(() => !TERMINAL_STATES.includes(task.status))
const showPublishDecision = computed(() => {
  const path = task.publish_decision_path
  if (!path || path === 'pending') return false
  if (path === 'blocked' && TERMINAL_STATES.includes(task.status)) return false
  return true
})
const traceText = computed(() => JSON.stringify(task.trace || {}, null, 2))
const taskPrimaryMessage = computed(() => {
  if (task.error_message) return task.error_message
  if (task.error_code) return task.error_code
  if (task.publish_decision_path && !['manual_post', 'pending'].includes(task.publish_decision_path)) {
    return getPublishDecisionDescription(task)
  }
  return getStatusDescription('task', task.status)
})

async function load(silent = false) {
  if (!silent) isLoading.value = true
  loadError.value = ''

  try {
    Object.assign(task, await unwrap(api.get(`/tasks/${route.params.id}`)))
    if (task.status && !TERMINAL_STATES.includes(task.status)) {
      polling.start()
    } else {
      polling.stop()
    }
  } catch (error) {
    if (!silent) loadError.value = describeError(error, t('taskDetail.loadFailed'))
  } finally {
    if (!silent) isLoading.value = false
  }
}

const polling = usePolling(() => load(true), 3000)

async function approve() {
  const ok = await confirmAction({
    title: t('signoff.approve'),
    message: t('confirm.danger'),
    confirmLabel: t('signoff.approve'),
    danger: true,
  })
  if (!ok) return
  return approveInner()
}
async function approveInner() {
  if (activeAction.value) return

  activeAction.value = 'approve'
  message.value = ''
  try {
    await unwrap(api.post(`/tasks/${route.params.id}/approve`, { publish_immediately: true }))
    messageType.value = 'success'
    message.value = t('taskDetail.approved')
    await load()
  } catch (error) {
    messageType.value = 'error'
    message.value = describeError(error, t('taskDetail.approveFailed'))
  } finally {
    activeAction.value = ''
  }
}

async function abort() {
  if (activeAction.value) return

  activeAction.value = 'abort'
  message.value = ''
  try {
    await unwrap(api.post(`/tasks/${route.params.id}/abort`))
    messageType.value = 'success'
    message.value = t('taskDetail.aborted')
    await load()
  } catch (error) {
    messageType.value = 'error'
    message.value = describeError(error, t('taskDetail.abortFailed'))
  } finally {
    activeAction.value = ''
  }
}

async function dismiss() {
  if (activeAction.value) return
  activeAction.value = 'dismiss'
  message.value = ''
  try {
    await unwrap(api.post(`/tasks/${route.params.id}/dismiss`))
    messageType.value = 'success'
    message.value = t('taskDetail.acked')
    await load()
  } catch (err) {
    messageType.value = 'error'
    message.value = describeError(err, t('taskDetail.ackFailed'))
  } finally {
    activeAction.value = ''
  }
}

async function retry() {
  if (activeAction.value) return
  activeAction.value = 'retry'
  message.value = ''
  try {
    const payload = task.persona_id ? { persona_id: task.persona_id } : {}
    const result = await unwrap(api.post('/tasks/trigger', payload))
    messageType.value = 'success'
    message.value = t('triggerModal.success', { id: result.id })
    toast.success(message.value)
  } catch (err) {
    messageType.value = 'error'
    message.value = describeError(err, t('taskDetail.retryFailed'))
  } finally {
    activeAction.value = ''
  }
}

onMounted(load)
</script>

<style scoped>
.task-hero {
  align-items: end;
}

.task-summary-card {
  background: var(--panel);
}
</style>
