import { onBeforeUnmount, ref } from 'vue'

/**
 * Visibility-aware polling helper with overlap protection and automatic unmount cleanup.
 */
export function usePolling(task: () => Promise<unknown>, intervalMs: number) {
  const active = ref(false)
  let timer: number | null = null
  let inFlight = false

  async function tick() {
    if (inFlight) return
    if (typeof document !== 'undefined' && document.hidden) return
    inFlight = true
    try {
      await task()
    } finally {
      inFlight = false
    }
  }

  function start() {
    if (timer !== null) return
    active.value = true
    timer = window.setInterval(() => {
      void tick()
    }, intervalMs)
  }

  function stop() {
    if (timer !== null) {
      window.clearInterval(timer)
      timer = null
    }
    active.value = false
  }

  onBeforeUnmount(stop)

  return { active, start, stop }
}
