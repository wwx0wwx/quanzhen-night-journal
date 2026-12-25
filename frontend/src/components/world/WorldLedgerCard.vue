<template>
  <div class="grid two">
    <!-- Left: Inventory, Body Marks, Active Threads -->
    <div class="panel panel-pad stack">
      <div class="section-title">
        {{ t('world.inventoryTitle') }}
      </div>
      <div class="list">
        <div
          v-for="item in state.ledger?.physical_state?.inventory || []"
          :key="item.name"
          class="list-item stack gap-xs"
        >
          <div class="split">
            <strong>{{ item.name }}<span v-if="item.quantity !== null && item.quantity !== undefined"> ×{{ item.quantity }}</span></strong>
            <div class="button-row">
              <span class="tag">{{ item.status }}</span>
              <button
                v-if="item.status === 'carried'"
                class="btn ghost btn-small"
                type="button"
                @click="mutateItem('use', item.name)"
              >
                {{ t('world.itemUse') }}
              </button>
              <button
                class="btn danger btn-small"
                type="button"
                @click="mutateItem('remove', item.name)"
              >
                {{ t('common.delete') }}
              </button>
            </div>
          </div>
          <div class="muted">
            {{ item.condition }} · {{ item.origin_note }}
          </div>
        </div>
      </div>
      <div class="button-row">
        <input
          v-model.trim="newItem.name"
          class="select-compact"
          :placeholder="t('world.itemNamePlaceholder')"
        >
        <input
          v-model.trim="newItem.condition"
          class="flex-1 min-w-200"
          :placeholder="t('world.itemCondPlaceholder')"
        >
        <button
          class="btn primary btn-small"
          type="button"
          :disabled="!newItem.name"
          @click="addItem"
        >
          {{ t('world.itemAdd') }}
        </button>
      </div>

      <div v-if="(state.ledger?.physical_state?.body_marks || []).length">
        <div class="muted">
          {{ t('world.bodyMarks') }}
        </div>
        <div class="button-row mt-sm">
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
          class="list-item stack gap-xs"
        >
          <div class="split">
            <strong>{{ th.title }}</strong>
            <div class="button-row">
              <span
                class="tag"
                :class="th.status === 'resolved' ? 'tag-success' : 'tag-warning'"
              >{{ th.status }} · {{ th.touches }}</span>
              <button
                class="btn ghost btn-small"
                type="button"
                @click="toggleThread(th)"
              >
                {{ th.status === 'resolved' ? t('world.reopenThread') : t('world.resolveThread') }}
              </button>
            </div>
          </div>
          <div class="muted">
            {{ th.summary }}
          </div>
        </div>
      </div>
    </div>

    <!-- Right: Marginalia & Active Facts -->
    <div class="panel panel-pad stack">
      <div class="section-title">
        {{ t('world.marginaliaTitle') }}
      </div>
      <div class="stack gap-xs">
        <div class="button-row">
          <input
            v-model.number="manualMarg.target_post_id"
            type="number"
            min="1"
            class="select-compact"
            :placeholder="t('world.margPostIdPlaceholder')"
          >
          <input
            v-model.trim="manualMarg.note"
            class="flex-1 min-w-200"
            maxlength="160"
            :placeholder="t('world.margNotePlaceholder')"
          >
          <button
            class="btn primary btn-small"
            type="button"
            :disabled="!manualMarg.target_post_id || !manualMarg.note"
            @click="submitManualMarginalia"
          >
            {{ t('world.margSubmit') }}
          </button>
        </div>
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
          class="list-item stack gap-xs"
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
          class="list-item stack gap-xs"
        >
          <div class="split">
            <strong>{{ fact.subject }}</strong>
            <div class="button-row">
              <span class="tag">《{{ fact.source_post_title }}》</span>
              <button
                class="btn ghost btn-small"
                type="button"
                @click="markFact(fact.id, 'confirmed')"
              >
                {{ t('world.factConfirm') }}
              </button>
              <button
                class="btn ghost btn-small"
                type="button"
                @click="markFact(fact.id, 'superseded')"
              >
                {{ t('world.factArchive') }}
              </button>
            </div>
          </div>
          <div class="muted">
            {{ fact.claim }}
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { reactive } from 'vue'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../../api'
import { useToastStore } from '../../stores/toast'
import { describeError } from '../../utils/errors'
import AppEmpty from '../AppEmpty.vue'

defineProps<{
  state: Record<string, any>
}>()
const emit = defineEmits<{ changed: [] }>()

const { t } = useI18n()
const toast = useToastStore()

const newItem = reactive({ name: '', condition: '' })
const manualMarg = reactive({ target_post_id: undefined as number | undefined, note: '' })

async function addItem() {
  if (!newItem.name) return
  try {
    await unwrap(api.post('/world/inventory', { action: 'add', name: newItem.name, condition: newItem.condition }))
    newItem.name = ''
    newItem.condition = ''
    toast.success(t('toast.saved'))
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  }
}

async function mutateItem(action: string, name: string) {
  try {
    await unwrap(api.post('/world/inventory', { action, name }))
    toast.success(t('toast.saved'))
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  }
}

async function toggleThread(th: { id: string; status: string }) {
  const next = th.status === 'resolved' ? 'active' : 'resolved'
  try {
    await unwrap(api.put(`/world/threads/${th.id}`, { status: next }))
    toast.success(t('toast.saved'))
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  }
}

async function submitManualMarginalia() {
  if (!manualMarg.target_post_id || !manualMarg.note) return
  try {
    await unwrap(
      api.post('/world/marginalia', {
        target_post_id: manualMarg.target_post_id,
        note: manualMarg.note,
      }),
    )
    manualMarg.note = ''
    toast.success(t('world.margSuccess'))
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  }
}

async function markFact(id: number, status: 'confirmed' | 'superseded') {
  try {
    await unwrap(api.put(`/world/facts/${id}`, { status }))
    toast.success(t('toast.saved'))
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  }
}
</script>
