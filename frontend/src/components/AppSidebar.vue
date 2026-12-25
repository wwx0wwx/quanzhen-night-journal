<template>
  <aside
    class="app-sidebar"
    :class="{ open: open }"
  >
    <div class="sidebar-brand">
      <div
        class="sidebar-logo"
        aria-hidden="true"
      >
        {{ locale === 'en' ? 'Q' : '夜' }}
      </div>
      <div class="sidebar-brand-text">
        <div class="sidebar-brand-title">
          {{ brandTitle }}
        </div>
        <div class="sidebar-brand-sub">
          <span
            class="status-dot"
            :class="isHibernating ? 'sleeping' : 'ok'"
          />
          {{ isHibernating ? t('sidebar.sleeping') : brandStatus }}
        </div>
      </div>
    </div>

    <nav
      class="sidebar-nav"
      :aria-label="t('nav.aria')"
    >
      <RouterLink
        to="/admin/"
        class="sidebar-link"
        :class="{ active: isActive('/admin/', true) }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">⌂</span>
        <span>{{ t('nav.home') }}</span>
        <span
          v-if="pendingCount > 0"
          class="sidebar-badge"
        >{{ pendingCount > 99 ? '99+' : pendingCount }}</span>
      </RouterLink>

      <div class="sidebar-section-label">
        {{ t('nav.writing') }}
      </div>
      <RouterLink
        to="/admin/posts"
        class="sidebar-link"
        :class="{ active: isActive('/admin/posts') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'P' : '文' }}</span>
        <span>{{ t('nav.posts') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/tasks"
        class="sidebar-link"
        :class="{ active: isActive('/admin/tasks') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'T' : '任' }}</span>
        <span>{{ t('nav.tasks') }}</span>
      </RouterLink>

      <div class="sidebar-section-label">
        {{ t('nav.personaMemory') }}
      </div>
      <RouterLink
        to="/admin/personas"
        class="sidebar-link"
        :class="{ active: isActive('/admin/personas') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'R' : '角' }}</span>
        <span>{{ t('nav.personas') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/memories"
        class="sidebar-link"
        :class="{ active: isActive('/admin/memories') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'M' : '记' }}</span>
        <span>{{ t('nav.memories') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/world"
        class="sidebar-link"
        :class="{ active: isActive('/admin/world') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'W' : '局' }}</span>
        <span>{{ t('nav.world') }}</span>
      </RouterLink>

      <div class="sidebar-section-label">
        {{ t('nav.runSafe') }}
      </div>
      <RouterLink
        to="/admin/settings"
        class="sidebar-link"
        :class="{ active: isActive('/admin/settings') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'S' : '设' }}</span>
        <span>{{ t('nav.settings') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/ghost"
        class="sidebar-link"
        :class="{ active: isActive('/admin/ghost') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'B' : '备' }}</span>
        <span>{{ t('nav.backup') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/audit"
        class="sidebar-link"
        :class="{ active: isActive('/admin/audit') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'L' : '志' }}</span>
        <span>{{ t('nav.audit') }}</span>
      </RouterLink>

      <div class="sidebar-section-label">
        {{ t('nav.moreTools') }}
      </div>
      <RouterLink
        to="/admin/sensory"
        class="sidebar-link"
        :class="{ active: isActive('/admin/sensory') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'E' : '感' }}</span>
        <span>{{ t('nav.sensory') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/folder-monitors"
        class="sidebar-link"
        :class="{ active: isActive('/admin/folder-monitors') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">{{ locale === 'en' ? 'F' : '监' }}</span>
        <span>{{ t('nav.folderMonitors') }}</span>
      </RouterLink>
      <RouterLink
        to="/admin/about"
        class="sidebar-link"
        :class="{ active: isActive('/admin/about') }"
        @click="emitClose"
      >
        <span class="sidebar-link-icon">?</span>
        <span>{{ t('nav.about') }}</span>
      </RouterLink>
    </nav>

    <div class="sidebar-footer">
      <a
        v-if="publicBlogUrl"
        :href="publicBlogUrl"
        target="_blank"
        rel="noopener"
        class="sidebar-blog-link"
      >
        <span>{{ t('sidebar.openBlog') }}</span>
        <span>↗</span>
      </a>
      <div class="sidebar-user">
        <div class="sidebar-user-avatar">
          {{ avatarLetter }}
        </div>
        <div class="sidebar-user-meta">
          <div class="sidebar-user-name">
            {{ auth.username || 'admin' }}
          </div>
          <div class="sidebar-user-role">
            {{ t('common.administrator') }}
          </div>
        </div>
      </div>
      <div class="sidebar-actions">
        <LanguageToggle />
        <ThemeToggle />
        <button
          class="btn ghost btn-small flex-1"
          type="button"
          @click="handleLogout"
        >
          {{ t('common.logout') }}
        </button>
      </div>
      <div class="sidebar-version-row">
        <span>{{ t('sidebar.versionLabel') }}</span>
        <code>v{{ appVersion }}</code>
      </div>
    </div>
  </aside>
</template>

<script setup>
import { computed, onBeforeUnmount, onMounted, reactive } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useI18n } from 'vue-i18n'

import { api, unwrap } from '../api'
import { useAuthStore } from '../stores/auth'
import LanguageToggle from './LanguageToggle.vue'
import ThemeToggle from './ThemeToggle.vue'

defineProps({
  open: { type: Boolean, default: false },
  pendingCount: { type: Number, default: 0 },
  isHibernating: { type: Boolean, default: false },
})

const emit = defineEmits(['close'])
const appVersion = typeof __APP_VERSION__ !== 'undefined' ? __APP_VERSION__ : '3.1.0'

const auth = useAuthStore()
const router = useRouter()
const route = useRoute()
const { t, locale } = useI18n()
const branding = reactive({
  siteTitle: '',
  panelTitle: '',
  panelStatusText: '',
  blogBaseUrl: '',
})

const publicBlogUrl = computed(() => {
  const u = String(branding.blogBaseUrl || '').trim()
  return u.startsWith('http://') || u.startsWith('https://') ? u : ''
})

const brandTitle = computed(
  () => branding.panelTitle.trim() || branding.siteTitle.trim() || t('common.appName'),
)
const brandStatus = computed(() => {
  const template = branding.panelStatusText.trim() || t('common.loggedInAs', { user: '{user}' })
  return renderStatusText(template)
})
const avatarLetter = computed(() => String(auth.username || 'A').slice(0, 1).toUpperCase())

function isActive(path, exact = false) {
  if (exact) return route.path === path
  return route.path === path || route.path.startsWith(`${path}/`) || route.path.startsWith(path)
}

function renderStatusText(template) {
  const value = String(template || '').trim() || t('common.loggedInAs', { user: '{user}' })
  return value.includes('{user}') ? value.replaceAll('{user}', auth.username || 'admin') : value
}

function applyBranding(detail = {}) {
  if (Object.prototype.hasOwnProperty.call(detail, 'site.title')) {
    branding.siteTitle = String(detail['site.title'] || '')
  }
  if (Object.prototype.hasOwnProperty.call(detail, 'panel.title')) {
    branding.panelTitle = String(detail['panel.title'] || '')
  }
  if (Object.prototype.hasOwnProperty.call(detail, 'panel.status_text')) {
    branding.panelStatusText = String(detail['panel.status_text'] || '')
  }
  if (Object.prototype.hasOwnProperty.call(detail, 'hugo.base_url')) {
    branding.blogBaseUrl = String(detail['hugo.base_url'] || '')
  }
}

async function loadBranding() {
  try {
    const data = await unwrap(api.get('/config'))
    applyBranding({
      'site.title': data['site.title']?.value,
      'panel.title': data['panel.title']?.value,
      'panel.status_text': data['panel.status_text']?.value,
      'hugo.base_url': data['hugo.base_url']?.value,
    })
  } catch {
    // keep defaults
  }
}

function handleConfigUpdated(event) {
  applyBranding(event.detail || {})
}

function emitClose() {
  emit('close')
}

async function handleLogout() {
  emitClose()
  await auth.logout()
  router.push('/admin/login')
}

onMounted(async () => {
  window.addEventListener('admin-config-updated', handleConfigUpdated)
  await loadBranding()
})

onBeforeUnmount(() => {
  window.removeEventListener('admin-config-updated', handleConfigUpdated)
})
</script>

<style scoped>
.sidebar-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}
</style>
