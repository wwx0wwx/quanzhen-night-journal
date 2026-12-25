<template>
  <section class="stack">
    <div class="hero posts-hero">
      <div>
        <h1>{{ t('posts.title') }}</h1>
        <p>{{ t('posts.subtitle') }}</p>
      </div>
      <div class="button-row posts-hero-actions">
        <button
          class="btn primary"
          type="button"
          :disabled="actionBusy"
          :data-tooltip="t('posts.tooltipWrite')"
          @click="showTriggerModal = true"
        >
          {{ t('posts.writeNow') }}
        </button>
        <RouterLink
          class="btn ghost"
          to="/admin/posts/new"
          :data-tooltip="t('posts.tooltipNew')"
        >
          {{ t('posts.newPost') }}
        </RouterLink>
        <button
          class="btn ghost"
          type="button"
          :disabled="isLoading"
          @click="load"
        >
          {{ t('posts.refreshList') }}
        </button>
      </div>
    </div>

    <form
      class="panel panel-pad toolbar posts-toolbar"
      @submit.prevent="load"
    >
      <label class="field">
        <span>{{ t('posts.statusFilter') }}</span>
        <select
          v-model="status"
          :disabled="isLoading"
        >
          <option value="">{{ t('common.all') }}</option>
          <option
            v-for="item in POST_STATUS_OPTIONS"
            :key="item"
            :value="item"
          >
            {{ getStatusLabel('post', item) }}
          </option>
        </select>
      </label>
      <label class="field">
        <span>{{ t('posts.search') }}</span>
        <input
          v-model.trim="keyword"
          :disabled="isLoading"
          :placeholder="t('posts.searchPlaceholder')"
        >
      </label>
      <label class="field">
        <span>{{ t('posts.sort') }}</span>
        <select
          v-model="sort"
          :disabled="isLoading"
        >
          <option value="updated_desc">{{ t('posts.sortUpdatedDesc') }}</option>
          <option value="published_desc">{{ t('posts.sortPublishedDesc') }}</option>
          <option value="created_desc">{{ t('posts.sortCreatedDesc') }}</option>
          <option value="updated_asc">{{ t('posts.sortUpdatedAsc') }}</option>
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

    <div
      v-if="actionError || actionSuccess"
      class="stack"
    >
      <div
        v-if="actionError"
        class="status-banner error"
      >
        {{ actionError }}
      </div>
      <div
        v-if="actionSuccess"
        class="status-banner success"
      >
        {{ actionSuccess }}
      </div>
    </div>

    <AppLoading
      v-if="isLoading"
      :title="t('posts.loadingTitle')"
      :description="t('posts.loadingDesc')"
    />

    <AppError
      v-else-if="loadError"
      :title="t('posts.loadError')"
      :message="loadError"
      :action-label="t('common.retry')"
      @retry="load"
    />

    <AppEmpty
      v-else-if="!posts.length"
      :title="t('posts.emptyTitle')"
      :description="t('posts.emptyDesc')"
      :action-label="t('empty.writeCta')"
      @action="showTriggerModal = true"
    />

    <template v-else>
      <div class="panel panel-pad posts-ledger-meta">
        <div class="button-row">
          <label class="button-row gap-xs">
            <input
              type="checkbox"
              :checked="allSelected"
              @change="toggleSelectAll"
            >
            <span>{{ t('posts.selectAll') }}</span>
          </label>
          <strong>{{ t('posts.ledgerSummary', { total, page, totalPages, count: posts.length }) }}</strong>
        </div>
        <div class="muted">
          {{ t('posts.ledgerHint') }}
        </div>
      </div>

      <div
        v-if="selectedIds.length"
        class="batch-bar"
      >
        <span>{{ t('posts.batchSelected', { n: selectedIds.length }) }}</span>
        <label class="button-row gap-xs">
          <input
            v-model="cleanupMemories"
            type="checkbox"
          >
          <span class="muted">{{ t('posts.batchCleanupMemories') }}</span>
        </label>
        <div class="button-row">
          <button
            class="btn ghost btn-small"
            type="button"
            :disabled="batchBusy"
            @click="runBatch('archive')"
          >
            {{ t('posts.batchArchive') }}
          </button>
          <button
            class="btn danger btn-small"
            type="button"
            :disabled="batchBusy"
            @click="runBatch('delete')"
          >
            {{ t('posts.batchDelete') }}
          </button>
          <button
            class="btn ghost btn-small"
            type="button"
            :disabled="batchBusy"
            @click="selectedIds = []"
          >
            {{ t('common.clear') }}
          </button>
        </div>
      </div>

      <div class="list">
        <article
          v-for="post in posts"
          :key="post.id"
          class="panel panel-pad stack post-card"
        >
          <div class="split">
            <div class="stack post-card-main">
              <div class="button-row">
                <input
                  type="checkbox"
                  :checked="selectedIds.includes(post.id)"
                  :aria-label="t('posts.selectPost', { id: post.id })"
                  @change="toggleSelect(post.id)"
                >
                <span
                  class="tag"
                  :class="getStatusClass('post', post.status)"
                >
                  {{ getStatusLabel('post', post.status) }}
                </span>
                <span
                  v-if="post.task_id"
                  class="tag"
                  :class="getPublishDecisionClass(post)"
                >
                  {{ getPublishDecisionLabel(post) }}
                </span>
                <span
                  v-if="post.review_reason"
                  class="tag tag-warning"
                >{{
                  getReviewReasonLabel(post.review_reason)
                }}</span>
                <span
                  v-if="post.task_error_code"
                  class="tag tag-danger"
                >{{
                  describeErrorCode(post.task_error_code)
                }}</span>
                <span
                  v-if="post.qa_risk_level && post.qa_risk_level !== 'unknown'"
                  class="tag"
                >
                  {{ post.qa_risk_level }}
                </span>
              </div>

              <div class="stack post-card-heading gap-xs">
                <div class="post-card-kicker">
                  {{ t('posts.dossierId', { id: post.id }) }}
                </div>
                <RouterLink
                  class="post-title-link"
                  :to="`/admin/posts/${post.id}`"
                >
                  {{ post.title || t('posts.untitled', { id: post.id }) }}
                </RouterLink>
                <div class="muted">
                  Slug: {{ post.slug || '-' }}
                </div>
              </div>

              <div class="post-summary">
                {{ post.summary || t('posts.noSummary') }}
              </div>

              <dl class="meta-grid">
                <div>
                  <dt>{{ t('posts.metaSource') }}</dt>
                  <dd>{{ post.task_id ? t('posts.sourceAuto') : t('posts.sourceManual') }}</dd>
                </div>
                <div>
                  <dt>{{ t('posts.persona') }}</dt>
                  <dd>{{ personaName(post.persona_id) }}</dd>
                </div>
                <div>
                  <dt>{{ t('posts.metaTask') }}</dt>
                  <dd>
                    <RouterLink
                      v-if="post.task_id"
                      :to="`/admin/tasks/${post.task_id}`"
                    >
                      #{{ post.task_id }}
                    </RouterLink>
                    <span v-else>-</span>
                  </dd>
                </div>
                <div>
                  <dt>{{ t('posts.metaTaskStatus') }}</dt>
                  <dd>{{ post.task_status ? getStatusLabel('task', post.task_status) : '-' }}</dd>
                </div>
                <div>
                  <dt>{{ t('posts.metaPublishedAt') }}</dt>
                  <dd>{{ formatDateTimeWithRelative(post.published_at) }}</dd>
                </div>
                <div>
                  <dt>{{ t('posts.metaUpdatedAt') }}</dt>
                  <dd>{{ formatDateTimeWithRelative(post.updated_at) }}</dd>
                </div>
                <div>
                  <dt>{{ t('posts.metaQueueWait') }}</dt>
                  <dd>{{ formatDurationMs(post.queue_wait_ms) }}</dd>
                </div>
              </dl>

              <div
                v-if="post.task_id"
                class="muted"
              >
                {{ t('posts.decisionPrefix') }}{{ getPublishDecisionDescription(post) }}
              </div>

              <div
                v-if="post.human_approved && !post.human_approval_recorded"
                class="status-banner warning"
              >
                {{ t('posts.legacyApprovalHint') }}
              </div>

              <div
                v-if="post.task_error_message"
                class="status-banner error"
              >
                {{ post.task_error_message }}
              </div>
            </div>

            <div class="button-row post-card-actions">
              <div class="post-card-actions-label">
                {{ t('posts.actionsLabel') }}
              </div>
              <RouterLink
                class="btn ghost btn-small"
                :to="`/admin/posts/${post.id}`"
              >
                {{ t('posts.actionEdit') }}
              </RouterLink>
              <a
                v-if="post.status === 'published' && publicPostUrl(post)"
                class="btn ghost btn-small"
                :href="publicPostUrl(post)"
                target="_blank"
                rel="noopener noreferrer"
              >
                {{ t('posts.viewLive') }} ↗
              </a>
              <RouterLink
                v-if="post.task_id"
                class="btn ghost btn-small"
                :to="`/admin/tasks/${post.task_id}`"
              >
                {{ t('posts.actionViewTask') }}
              </RouterLink>
              <button
                v-if="canPublish(post)"
                class="btn primary btn-small"
                type="button"
                :disabled="!!activeActionKey"
                :data-tooltip="t('posts.tooltipPublish')"
                @click="runAction(post, 'publish')"
              >
                {{ actionLabel(post, 'publish', t('posts.actionPublish')) }}
              </button>
              <button
                v-if="canApprove(post)"
                class="btn ghost btn-small"
                type="button"
                :disabled="!!activeActionKey"
                :data-tooltip="t('posts.tooltipApprove')"
                @click="runAction(post, 'approve')"
              >
                {{ actionLabel(post, 'approve', t('posts.actionApprove')) }}
              </button>
              <button
                v-if="canArchive(post)"
                class="btn ghost btn-small"
                type="button"
                :disabled="!!activeActionKey"
                :data-tooltip="t('posts.tooltipArchive')"
                @click="runAction(post, 'archive')"
              >
                {{ actionLabel(post, 'archive', t('posts.actionArchive')) }}
              </button>
            </div>
          </div>
        </article>
      </div>

      <div class="panel panel-pad split">
        <div class="muted">
          {{ t('posts.pagination', { page, totalPages, total }) }}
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

    <TriggerWriteModal
      :open="showTriggerModal"
      @close="showTriggerModal = false"
    />
  </section>
</template>

<script setup>
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { api, unwrap } from '../api'
import AppEmpty from '../components/AppEmpty.vue'
import AppError from '../components/AppError.vue'
import AppLoading from '../components/AppLoading.vue'
import TriggerWriteModal from '../components/TriggerWriteModal.vue'
import { confirmAction } from '../composables/useConfirm'
import { useToastStore } from '../stores/toast'
import { describeError, describeErrorCode } from '../utils/errors'
import {
  getPublishDecisionClass,
  getPublishDecisionDescription,
  getPublishDecisionLabel,
} from '../utils/publishDecision'
import { POST_STATUS_OPTIONS, getReviewReasonLabel, getStatusClass, getStatusLabel } from '../utils/statusMeta'
import { formatDateTimeWithRelative, formatDurationMs } from '../utils/time'

const { t } = useI18n()
const toast = useToastStore()
const posts = ref([])
const total = ref(0)
const status = ref('')
const keyword = ref('')
const sort = ref('updated_desc')
const page = ref(1)
const pageSize = 20
const personas = ref([])
const isLoading = ref(true)
const loadError = ref('')
const activeActionKey = ref('')
const actionError = ref('')
const actionSuccess = ref('')
const showTriggerModal = ref(false)
const selectedIds = ref([])
const cleanupMemories = ref(false)
const batchBusy = ref(false)
const publicBaseUrl = ref('')

const actionBusy = computed(() => !!activeActionKey.value || batchBusy.value)
const totalPages = computed(() => Math.max(1, Math.ceil(total.value / pageSize)))
const allSelected = computed(
  () => posts.value.length > 0 && posts.value.every((p) => selectedIds.value.includes(p.id)),
)

function publicPostUrl(post) {
  if (!publicBaseUrl.value || !post.slug) return ''
  return `${publicBaseUrl.value.replace(/\/$/, '')}/posts/${post.slug}/`
}

function toggleSelect(id) {
  if (selectedIds.value.includes(id)) {
    selectedIds.value = selectedIds.value.filter((item) => item !== id)
  } else {
    selectedIds.value = [...selectedIds.value, id]
  }
}

function toggleSelectAll() {
  if (allSelected.value) {
    selectedIds.value = []
  } else {
    selectedIds.value = posts.value.map((p) => p.id)
  }
}

function personaName(personaId) {
  if (!personaId) return t('posts.personaUnassigned')
  return personas.value.find((item) => item.id === personaId)?.name || `#${personaId}`
}

function canPublish(post) {
  return ['draft', 'approved', 'pending_review', 'publish_failed'].includes(post.status)
}

function canApprove(post) {
  return ['draft', 'pending_review'].includes(post.status)
}

function canArchive(post) {
  return post.status !== 'archived'
}

function actionLabel(post, action, idleLabel) {
  return activeActionKey.value === `${action}:${post.id}` ? t('common.busy') : idleLabel
}

function resetFilters() {
  status.value = ''
  keyword.value = ''
  sort.value = 'updated_desc'
  page.value = 1
  load()
}

function confirmMessage(post, action) {
  if (action === 'publish') return t('posts.confirmPublish', { title: post.title })
  if (action === 'approve') return t('posts.confirmApprove', { title: post.title })
  return t('posts.confirmArchive', { title: post.title })
}

async function load() {
  isLoading.value = true
  loadError.value = ''

  try {
    const [postData, personaData] = await Promise.all([
      unwrap(
        api.get('/posts', {
          params: {
            status: status.value || undefined,
            q: keyword.value || undefined,
            sort: sort.value,
            page: page.value,
            page_size: pageSize,
          },
        }),
      ),
      personas.value.length ? Promise.resolve(personas.value) : unwrap(api.get('/personas')),
    ])
    posts.value = postData.items || []
    total.value = postData.total || 0
    personas.value = personaData || []
    selectedIds.value = []
    if (!publicBaseUrl.value) {
      Promise.resolve(unwrap(api.get('/config')))
        .then((cfg) => {
          const base = cfg?.['hugo.base_url']?.value || ''
          if (typeof base === 'string') publicBaseUrl.value = base.trim()
        })
        .catch(() => {})
    }
  } catch (error) {
    loadError.value = describeError(error, t('posts.loadFailed'))
  } finally {
    isLoading.value = false
  }
}

function changePage(nextPage) {
  if (nextPage < 1 || nextPage > totalPages.value) return
  page.value = nextPage
  load()
}

async function runAction(post, action) {
  if (actionBusy.value) return
  const ok = await confirmAction({
    title: t('posts.actionsLabel'),
    message: confirmMessage(post, action),
    danger: action === 'archive',
  })
  if (!ok) return

  actionError.value = ''
  actionSuccess.value = ''
  activeActionKey.value = `${action}:${post.id}`

  try {
    await unwrap(api.post(`/posts/${post.id}/${action}`))
    const label = action === 'publish' ? t('posts.actionPublish') : action === 'approve' ? t('posts.actionApprove') : t('posts.actionArchive')
    actionSuccess.value = t('posts.actionSuccessMsg', { title: post.title, action: label })
    toast.success(actionSuccess.value)
    await load()
  } catch (error) {
    actionError.value = describeError(error, t('posts.actionFailed'))
    toast.error(actionError.value)
  } finally {
    activeActionKey.value = ''
  }
}

async function runBatch(action) {
  if (batchBusy.value || !selectedIds.value.length) return
  const ok = await confirmAction({
    title: action === 'delete' ? t('posts.batchDelete') : t('posts.batchArchive'),
    message: t('posts.batchConfirm', { action: action === 'delete' ? t('posts.batchDelete') : t('posts.batchArchive'), n: selectedIds.value.length }),
    danger: true,
  })
  if (!ok) return

  batchBusy.value = true
  actionError.value = ''
  actionSuccess.value = ''
  try {
    const payload = { ids: selectedIds.value, action }
    if (cleanupMemories.value) payload.cleanup_memories = true
    const res = await unwrap(api.post('/posts/batch', payload))
    actionSuccess.value = t('posts.batchSuccess', { n: res?.affected ?? selectedIds.value.length })
    toast.success(actionSuccess.value)
    selectedIds.value = []
    cleanupMemories.value = false
    await load()
  } catch (error) {
    actionError.value = describeError(error, t('posts.actionFailed'))
    toast.error(actionError.value)
  } finally {
    batchBusy.value = false
  }
}

onMounted(load)
</script>

<style scoped>
.posts-hero {
  align-items: end;
}

.posts-hero-actions {
  justify-content: flex-end;
}

.posts-toolbar {
  margin-bottom: 4px;
}

.posts-ledger-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 18px;
}

.posts-ledger-meta strong {
  display: block;
  font-family: var(--font-display);
  font-size: 1.08rem;
  letter-spacing: 0.06em;
}

.post-card {
  background: var(--panel-strong);
}

.post-card-heading {
  position: relative;
}

.post-card-kicker,
.post-card-actions-label {
  color: var(--accent-soft);
  font-size: 0.72rem;
  letter-spacing: 0.24em;
  text-transform: uppercase;
}

.post-card-actions {
  min-width: 138px;
  flex-direction: column;
  align-items: stretch;
}

.post-title-link {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.post-summary {
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

@media (max-width: 900px) {
  .posts-hero-actions,
  .posts-ledger-meta {
    justify-content: flex-start;
  }
}
</style>
