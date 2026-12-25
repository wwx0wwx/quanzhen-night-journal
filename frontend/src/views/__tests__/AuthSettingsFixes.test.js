import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { api } from '../../api'
import { useAuthStore } from '../../stores/auth'

vi.mock('../../api', async (importOriginal) => {
  const actual = await importOriginal()
  return {
    ...actual,
    api: {
      ...actual.api,
      get: vi.fn(),
      post: vi.fn(),
      put: vi.fn(),
      delete: vi.fn(),
    },
  }
})

describe('Auth 2FA intermediate state fix', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
  })

  it('keeps isLoggedIn false and username null when requires_2fa is true', async () => {
    api.post.mockResolvedValue({
      data: {
        code: 0,
        data: {
          requires_2fa: true,
          pre_auth_token: 'temp-token',
          is_logged_in: false,
          system_initialized: true,
          username: 'admin',
        },
      },
    })

    const store = useAuthStore()
    const res = await store.login({ username: 'admin', password: 'secret' })
    expect(res.requires_2fa).toBe(true)
    expect(store.isLoggedIn).toBe(false)
    expect(store.username).toBeNull()
  })

  it('sets isLoggedIn true when login completes without 2FA', async () => {
    api.post.mockResolvedValue({
      data: {
        code: 0,
        data: {
          requires_2fa: false,
          is_logged_in: true,
          system_initialized: true,
          username: 'admin',
        },
      },
    })

    const store = useAuthStore()
    await store.login({ username: 'admin', password: 'secret' })
    expect(store.isLoggedIn).toBe(true)
    expect(store.username).toBe('admin')
  })
})
