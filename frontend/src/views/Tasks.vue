<template>
  <section class="stack">
    <div class="hero tasks-hero">
      <div>
        <h1>{{ t('tasks.title') }}</h1>
        <p>{{ t('tasks.subtitle') }}</p>
      </div>
      <div class="button-row">
        <button
          class="btn ghost"
          type="button"
          :disabled="isLoading"
          @click="load"
        >
          {{ t('tasks.refreshList') }}
        </button>
      </div>
    </div>

    <form
      class="panel panel-pad toolbar tasks-toolbar"
      @submit.prevent="load"
    >
      <label class="field">
        <span>{{ t('tasks.statusFilter') }}</span>
        <select
          v-model="status"
          :disabled="isLoading"
        >
          <option value="">{{ t('common.all') }}</option>
          <option
            v-for="item in TASK_STATUS_OPTIONS"
            :key="item"
            :value="item"
          >
            {{ getStatusLabel('task', item) }}
          </option>
        </select>
      </label>
      <div class="button-row toolbar-actions">
        <button
          class="btn primary"
          type="submit"
          :disabled="isLoading"
        >
          {{ t('common.apply') }}
        </button>
        <button
          class="btn ghost"
          type="button"
          :disabled="isLoading"
          @click="resetFilters"
        >
          {{ t('common.clear') }}
        </button>
      </div>
    </form>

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

    <AppEmpty
      v-else-if="!tasks.length"
      :title="t('tasks.emptyTitle')"
      :description="t('tasks.emptyDesc')"
    />

    <template v-else>
      <div class="panel panel-pad tasks-ledger-meta">
        <div>
          <strong>{{ t('tasks.pageMeta', { total, page, totalPages }) }}</strong>
        </div>
      </div>

      <div class="list">
        <article
          v-for="task in tasks"
          :key="task.id"
          class="panel panel-pad stack task-card"
        >
          <div class="split">
            <div class="stack task-card-main">
              <div class="button-row">
                <span
                  class="tag"
                  :class="getStatusClass('task', task.status)"
                >
                  {{ getStatusLabel('task', task.status) }}
                </span>
                <span
                  v-if="showPublishDecision(task)"
                  class="tag"
                  :class="getPublishDecisionClass(task)"
                >
                  {{ getPublishDecisionLabel(task) }}
                </span>
                <span
                  v-if="task.error_code"
                  class="tag tag-danger"
                >{{
                  describeErrorCode(task.error_code) || task.error_code
                }}</span>
              </div>

              <div class="stack gap-xs">
                <div class="task-card-kicker">
                  {{ t('dashboard.taskN', { id: task.id }) }}
                </div>
                <div class="muted">
                  {{ getStatusDescription('task', task.status) }}
                </div>
              </div>

              <dl class="meta-grid">
                <div>
                  <dt>{{ t('taskDetail.source') }}</dt>
                  <dd>{{ task.trigger_source || '-' }}</dd>
                </div>
                <div>
                  <dt>{{ t('tasks.persona') }}</dt>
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

              <div
                v-if="task.error_message"
                class="status-banner error"
              >
                {{ task.error_message }}
              </div>
            </div>

            <div class="button-row task-card-actions">
              <div class="task-card-actions-label">
                {{ t('common.actions') }}
              </div>
              <RouterLink
                class="btn ghost btn-small"
                :to="`/admin/tasks/${task.id}`"
              >
                {{ t('tasks.viewDetail') }}
              </RouterLink>
              <RouterLink
                v-if="task.post_id"
                class="btn ghost btn-small"
                :to="`/admin/posts/${task.post_id}`"
              >
                {{ t('tasks.viewPost') }}
              </RouterLink>
            </div>
          </div>
        </article>
      </div>

      <div class="panel panel-pad split">
        <div class="muted">
          {{ t('tasks.pageMeta', { total, page, totalPages }) }}
        </div>
        <div class="button-row">
          <button
            class="btn ghost btn-small"
            :disabled="page <= 1 || isLoading"
            @click="changePage(page - 1)"
          >
            {{ t('common.prevPage') }}
          </button>
          <button
            class="btn ghost btn-small"
            :disabled="page >= totalPages || isLoading"
            @click="changePage(page + 1)"
          >
            {{ t('common.nextPage') }}
          </button>
        </div>
      </div>
    </template>
  </section>
</template>

<script setup>
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../api'
import AppEmpty from '../components/AppEmpty.vue'
import AppError from '../components/AppError.vue'
import AppLoading from '../components/AppLoading.vue'
import { describeError, describeErrorCode } from '../utils/errors'
import { getPublishDecisionClass, getPublishDecisionLabel } from '../utils/publishDecision'
import { getStatusClass, getStatusDescription, getStatusLabel } from '../utils/statusMeta'
import { formatDateTimeWithRelative, formatDurationMs } from '../utils/time'

const { t } = useI18n()

const TASK_STATUS_OPTIONS = [
  'queued',
  'preparing_context',
  'generating',
  'qa_checking',
  'rewrite_pending',
  'waiting_human_signoff',
  'ready_to_publish',
  'publishing',
  'published',
  'failed',
  'circuit_open',
  'aborted',
  'draft_saved',
]
import { usePolling } from '../composables/usePolling'

const TERMINAL_STATES = ['published', 'failed', 'circuit_open', 'aborted', 'draft_saved']

function showPublishDecision(task) {
  const path = task.publish_decision_path
  if (!path || path === 'pending') return false
  if (path === 'blocked' && TERMINAL_STATES.includes(task.status)) return false
  return true
}

const tasks = ref([])
const total = ref(0)
const status = ref('')
const page = ref(1)
const pageSize = 20
const isLoading = ref(true)
const loadError = ref('')

const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize)))
const hasActiveTask = computed(() =>
  tasks.value.some((item) => item?.status && !TERMINAL_STATES.includes(item.status)),
)

function resetFilters() {
  status.value = ''
  page.value = 1
  load()
}

const polling = usePolling(() => load(false), 4000)

async function load(showLoading = true) {
  if (showLoading) isLoading.value = true
  loadError.value = ''
  try {
    const data = await unwrap(
      api.get('/tasks', {
        params: {
          status: status.value || undefined,
          page: page.value,
          page_size: pageSize,
        },
      }),
    )
    tasks.value = data.items || []
    total.value = data.total || 0
    if (hasActiveTask.value) polling.start()
    else polling.stop()
  } catch (error) {
    loadError.value = describeError(error, t('tasks.loadFailed'))
  } finally {
    if (showLoading) isLoading.value = false
  }
}

function changePage(nextPage) {
  if (nextPage < 1 || nextPage > totalPages.value) return
  page.value = nextPage
  load()
}

onMounted(() => load(true))
</script>

<style scoped>
.tasks-hero {
  align-items: end;
}

.tasks-toolbar {
  margin-bottom: 4px;
}

.tasks-ledger-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 18px;
}

.tasks-ledger-meta strong {
  display: block;
  font-family: var(--font-display);
  font-size: 1.08rem;
  letter-spacing: 0.06em;
}

.task-card {
  background: var(--panel-strong);
}

.task-card-kicker,
.task-card-actions-label {
  color: var(--accent-soft);
  font-size: 0.72rem;
  letter-spacing: 0.24em;
  text-transform: uppercase;
}

.task-card-actions {
  min-width: 138px;
  flex-direction: column;
  align-items: stretch;
}
</style>
