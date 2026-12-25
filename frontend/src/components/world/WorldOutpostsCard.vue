<template>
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

    <!-- Event stream with retract for unconsumed admin stones -->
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
        class="list mt-sm"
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
              <button
                v-if="ev.source === 'admin_stone' && !ev.consumed_post_id"
                class="btn danger btn-small"
                type="button"
                @click="retractStone(ev.id)"
              >
                {{ t('world.retractStone') }}
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Full searchable outpost directory with optional raw node name mapping -->
    <details
      class="panel panel-pad world-bible-fold"
      @toggle="onDirectoryToggle"
    >
      <summary>
        <strong>{{ t('world.directoryToggle', { n: state.outposts?.total || 0 }) }}</strong>
      </summary>
      <div class="stack mt-md">
        <div class="button-row">
          <select
            v-model="filter.circuit"
            class="select-compact"
            @change="loadOutposts"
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
          <select
            v-model="filter.status"
            class="select-compact"
            @change="loadOutposts"
          >
            <option value="">
              {{ t('common.all') }}
            </option>
            <option value="online">
              {{ t('world.statusOnline') }}
            </option>
            <option value="silent">
              {{ t('world.outpostsSilent') }}
            </option>
            <option value="decommissioned">
              {{ t('world.outpostsDecommissioned') }}
            </option>
          </select>
          <input
            v-model.trim="filter.q"
            class="flex-1 min-w-200"
            :placeholder="t('world.searchOutpostPlaceholder')"
            @keyup.enter="loadOutposts"
          >
          <label class="button-row">
            <input
              v-model="filter.include_raw"
              type="checkbox"
              @change="loadOutposts"
            >
            <span class="muted">{{ t('world.showRawMapping') }}</span>
          </label>
          <button
            class="btn ghost btn-small"
            type="button"
            @click="loadOutposts"
          >
            {{ t('common.apply') }}
          </button>
        </div>

        <div class="world-clue-grid">
          <div
            v-for="node in outpostsList"
            :key="node.node_id"
            class="list-item stack gap-xs"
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
            <div
              v-if="filter.include_raw && node.raw_name"
              class="tag"
            >
              #{{ node.node_id }} · {{ node.country }} · {{ node.raw_name }}
            </div>
            <div class="muted">
              {{ node.keeper_note }}
            </div>
          </div>
        </div>
      </div>
    </details>
  </div>
</template>

<script setup lang="ts">
import { computed, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../../api'
import { useToastStore } from '../../stores/toast'
import { describeError } from '../../utils/errors'
import { formatDateTimeWithRelative } from '../../utils/time'
import AppEmpty from '../AppEmpty.vue'

const CIRCUIT_OPTIONS = ['京畿九坊', '东海泊道', '西域商道', '关外朔漠', '南疆瘴道']

const props = defineProps<{
  state: Record<string, any>
}>()
const emit = defineEmits<{ changed: [] }>()

const { t } = useI18n()
const toast = useToastStore()

const filter = reactive({ circuit: '', status: '', q: '', include_raw: false })
const outpostsList = ref<Record<string, any>[]>(Array.isArray(props.state?.notable_outposts) ? props.state.notable_outposts : [])
const loadedOnce = ref(false)

const circuitEntries = computed(() => Object.entries((props.state?.outposts?.circuits || {}) as Record<string, number>))

function outpostLabel(status?: string) {
  if (status === 'decommissioned') return t('world.outpostsDecommissioned')
  if (status === 'silent') return t('world.outpostsSilent')
  return t('world.statusOnline')
}

function outpostClass(status?: string) {
  if (status === 'decommissioned') return 'tag-danger'
  if (status === 'silent') return 'tag-warning'
  return 'tag-success'
}

async function onDirectoryToggle(e: Event) {
  const details = e.target as HTMLDetailsElement
  if (details?.open && !loadedOnce.value) {
    loadedOnce.value = true
    await loadOutposts()
  }
}

async function loadOutposts() {
  try {
    const res = await unwrap<{ items: Record<string, any>[] }>(
      api.get('/world/outposts', {
        params: {
          circuit: filter.circuit || undefined,
          status: filter.status || undefined,
          q: filter.q || undefined,
          include_raw: filter.include_raw,
          limit: 150,
        },
      }),
    )
    outpostsList.value = res?.items || []
  } catch (err) {
    toast.error(describeError(err))
  }
}

async function retractStone(eventId: number) {
  try {
    await unwrap(api.delete(`/world/events/${eventId}`))
    toast.success(t('world.retractSuccess'))
    emit('changed')
  } catch (err) {
    toast.error(describeError(err))
  }
}
</script>
