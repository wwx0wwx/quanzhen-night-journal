<template>
  <div class="grid two">
    <!-- Admin Password Change -->
    <div class="panel panel-pad stack">
      <div>
        <h2>{{ t('security.passwordTitle') }}</h2>
        <p class="muted m-0">
          {{ t('security.passwordDesc') }}
        </p>
      </div>
      <div
        v-if="pwdError"
        class="status-banner error"
      >
        {{ pwdError }}
      </div>
      <div
        v-if="pwdSuccess"
        class="status-banner success"
      >
        {{ pwdSuccess }}
      </div>
      <form
        class="stack"
        @submit.prevent="changePassword"
      >
        <label class="field">
          <span>{{ t('security.oldPassword') }}</span>
          <input
            v-model="pwdForm.old_password"
            type="password"
            autocomplete="current-password"
          >
        </label>
        <label class="field">
          <span>{{ t('security.newPassword') }}</span>
          <input
            v-model="pwdForm.new_password"
            type="password"
            autocomplete="new-password"
          >
        </label>
        <label class="field">
          <span>{{ t('security.confirmPassword') }}</span>
          <input
            v-model="pwdForm.confirm_password"
            type="password"
            autocomplete="new-password"
          >
        </label>
        <div class="button-row">
          <button
            class="btn primary"
            type="submit"
            :disabled="isPwdBusy"
          >
            {{ isPwdBusy ? t('common.saving') : t('security.changePasswordBtn') }}
          </button>
        </div>
      </form>
    </div>

    <!-- 2FA TOTP with Offline SVG QR Code -->
    <div class="panel panel-pad stack">
      <div class="split">
        <div>
          <h2>{{ t('twofa.settingsTitle') }}</h2>
          <p class="muted m-0">
            {{ t('twofa.settingsDesc') }}
          </p>
        </div>
        <span
          class="tag"
          :class="twofaStatus.enabled ? 'tag-success' : 'tag-warning'"
        >
          {{ twofaStatus.enabled ? t('common.enabled') : t('common.disabled') }}
        </span>
      </div>

      <div
        v-if="twofaError"
        class="status-banner error"
      >
        {{ twofaError }}
      </div>

      <div
        v-if="twofaSetup"
        class="stack"
      >
        <div class="status-banner info">
          {{ t('twofa.setupInstruction') }}
        </div>
        <QrCodeSvg
          v-if="twofaSetup.otpauth_url"
          :value="twofaSetup.otpauth_url"
        />
        <label class="field">
          <span>{{ t('twofa.manualSecret') }}</span>
          <input
            :value="twofaSetup.secret"
            readonly
          >
        </label>
        <label class="field">
          <span>{{ t('twofa.confirmCode') }}</span>
          <input
            v-model.trim="twofaConfirmCode"
            inputmode="numeric"
            :placeholder="t('twofa.codePlaceholder')"
          >
        </label>
        <div class="recovery-code-grid">
          <code
            v-for="code in twofaSetup.recovery_codes"
            :key="code"
          >{{ code }}</code>
        </div>
        <div class="button-row">
          <button
            class="btn primary"
            type="button"
            :disabled="isTwofaBusy"
            @click="confirmTwofa"
          >
            {{ t('twofa.confirmEnable') }}
          </button>
          <button
            class="btn ghost"
            type="button"
            :disabled="isTwofaBusy"
            @click="twofaSetup = null"
          >
            {{ t('common.cancel') }}
          </button>
        </div>
      </div>

      <div
        v-else-if="twofaStatus.enabled"
        class="stack"
      >
        <label class="field">
          <span>{{ t('twofa.currentPassword') }}</span>
          <input
            v-model="twofaDisable.password"
            type="password"
            autocomplete="current-password"
          >
        </label>
        <label class="field">
          <span>{{ t('twofa.code') }}</span>
          <input
            v-model.trim="twofaDisable.code"
            inputmode="numeric"
            :placeholder="t('twofa.codePlaceholder')"
          >
        </label>
        <button
          class="btn ghost"
          type="button"
          :disabled="isTwofaBusy"
          @click="disableTwofa"
        >
          {{ t('twofa.disable') }}
        </button>
      </div>

      <div
        v-else
        class="button-row"
      >
        <button
          class="btn primary"
          type="button"
          :disabled="isTwofaBusy"
          @click="startTwofaSetup"
        >
          {{ t('twofa.enable') }}
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'

import { api, unwrap } from '../../api'
import { useToastStore } from '../../stores/toast'
import { describeError } from '../../utils/errors'
import QrCodeSvg from '../QrCodeSvg.vue'

type TwofaSetup = {
  secret: string
  otpauth_url?: string
  recovery_codes: string[]
}

const { t } = useI18n()
const router = useRouter()
const toast = useToastStore()

const isPwdBusy = ref(false)
const pwdError = ref('')
const pwdSuccess = ref('')
const pwdForm = reactive({ old_password: '', new_password: '', confirm_password: '' })

const isTwofaBusy = ref(false)
const twofaError = ref('')
const twofaStatus = reactive({ enabled: false, confirmed: false })
const twofaSetup = ref<TwofaSetup | null>(null)
const twofaConfirmCode = ref('')
const twofaDisable = reactive({ password: '', code: '' })

async function reloadTwofaStatus() {
  try {
    Object.assign(twofaStatus, await unwrap<Record<string, unknown>>(api.get('/auth/2fa/status')))
  } catch {
    // ignore in minimal test mocks
  }
}

async function changePassword() {
  pwdError.value = ''
  pwdSuccess.value = ''
  if (!pwdForm.old_password || pwdForm.new_password.length < 8) {
    pwdError.value = t('security.passwordTooShort')
    return
  }
  if (pwdForm.new_password !== pwdForm.confirm_password) {
    pwdError.value = t('security.passwordMismatch')
    return
  }
  isPwdBusy.value = true
  try {
    await unwrap(
      api.post('/auth/change-password', {
        old_password: pwdForm.old_password,
        new_password: pwdForm.new_password,
      }),
    )
    pwdForm.old_password = ''
    pwdForm.new_password = ''
    pwdForm.confirm_password = ''
    pwdSuccess.value = t('security.passwordChanged')
    toast.success(t('security.passwordChanged'))
    window.setTimeout(() => {
      void router.push('/admin/login')
    }, 1200)
  } catch (err) {
    pwdError.value = describeError(err, t('security.passwordChangeFailed'))
  } finally {
    isPwdBusy.value = false
  }
}

async function startTwofaSetup() {
  if (isTwofaBusy.value) return
  isTwofaBusy.value = true
  twofaError.value = ''
  try {
    twofaSetup.value = await unwrap<TwofaSetup>(api.post('/auth/2fa/setup'))
    twofaConfirmCode.value = ''
    toast.success(t('twofa.setupStarted'))
  } catch (err) {
    twofaError.value = describeError(err, t('twofa.setupFailed'))
  } finally {
    isTwofaBusy.value = false
  }
}

async function confirmTwofa() {
  if (isTwofaBusy.value) return
  isTwofaBusy.value = true
  twofaError.value = ''
  try {
    await unwrap(api.post('/auth/2fa/confirm', { code: twofaConfirmCode.value }))
    twofaSetup.value = null
    twofaConfirmCode.value = ''
    await reloadTwofaStatus()
    toast.success(t('twofa.enabledToast'))
  } catch (err) {
    twofaError.value = describeError(err, t('twofa.confirmFailed'))
  } finally {
    isTwofaBusy.value = false
  }
}

async function disableTwofa() {
  if (isTwofaBusy.value) return
  isTwofaBusy.value = true
  twofaError.value = ''
  try {
    await unwrap(api.post('/auth/2fa/disable', { password: twofaDisable.password, code: twofaDisable.code }))
    twofaDisable.password = ''
    twofaDisable.code = ''
    await reloadTwofaStatus()
    toast.success(t('twofa.disabledToast'))
  } catch (err) {
    twofaError.value = describeError(err, t('twofa.disableFailed'))
  } finally {
    isTwofaBusy.value = false
  }
}

onMounted(() => {
  void reloadTwofaStatus()
})
</script>
