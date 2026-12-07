import { useEffect, useRef, type MutableRefObject } from 'react'
import { subscribeSharedGlobalEvents, type GlobalEvent } from '../lib/global-events'
import { fetchThread } from '../lib/stream'
import type { ConversationMessage } from '../types'

interface UseLiveSyncOptions {
  activeIdRef: MutableRefObject<string | null>
  controllerRef: MutableRefObject<AbortController | null>
  refreshThreads: () => Promise<void>
  refreshProjects: () => Promise<void>
  refreshScheduledTasks: () => Promise<void>
  onActiveRunDetected: (threadId: string, runId: string) => void
  onMessagesSynced: (
    updater: (current: ConversationMessage[]) => ConversationMessage[],
  ) => void
}

const FALLBACK_POLL_MS = 15_000

/**
 * Push-driven state synchronization backed by `GET /api/events/stream`.
 * Replaces the legacy 1.5s/3s aggressive polling loops with targeted invalidation
 * and falls back to low-frequency reconciliation only when disconnected or when
 * the tab becomes visible again.
 */
export function useLiveSync({
  activeIdRef,
  controllerRef,
  refreshThreads,
  refreshProjects,
  refreshScheduledTasks,
  onActiveRunDetected,
  onMessagesSynced,
}: UseLiveSyncOptions) {
  const callbacksRef = useRef({
    refreshThreads,
    refreshProjects,
    refreshScheduledTasks,
    onActiveRunDetected,
    onMessagesSynced,
  })
  callbacksRef.current = {
    refreshThreads,
    refreshProjects,
    refreshScheduledTasks,
    onActiveRunDetected,
    onMessagesSynced,
  }

  useEffect(() => {
    let disposed = false
    let streamConnected = false
    let threadSyncPending = false

    const syncThreadsAndActive = async () => {
      if (disposed || threadSyncPending) return
      threadSyncPending = true
      try {
        await callbacksRef.current.refreshThreads()
        const id = activeIdRef.current
        if (id && !controllerRef.current) {
          const detail = await fetchThread(id)
          if (!disposed && id === activeIdRef.current && !controllerRef.current) {
            if (detail.active_run) {
              callbacksRef.current.onActiveRunDetected(id, detail.active_run.id)
            } else {
              callbacksRef.current.onMessagesSynced((current) =>
                current.length === detail.messages.length &&
                current.every((item, index) => item.id === detail.messages[index].id)
                  ? current
                  : detail.messages,
              )
            }
          }
        }
      } catch {
        /* Transient fetch failures recover on the next push or reconnect. */
      } finally {
        threadSyncPending = false
      }
    }

    const syncAll = () => {
      void syncThreadsAndActive()
      void callbacksRef.current.refreshProjects().catch(() => undefined)
      void callbacksRef.current.refreshScheduledTasks().catch(() => undefined)
    }

    const handleEvent = (event: GlobalEvent) => {
      if (disposed) return
      switch (event.kind) {
        case 'threads_changed':
        case 'runs_changed':
        case 'queue_changed':
          void syncThreadsAndActive()
          break
        case 'projects_changed':
          void callbacksRef.current.refreshProjects().catch(() => undefined)
          break
        case 'schedules_changed':
          void callbacksRef.current.refreshScheduledTasks().catch(() => undefined)
          break
        case 'resync_required':
          syncAll()
          break
        default:
          break
      }
    }

    const unsubscribe = subscribeSharedGlobalEvents({
      onEvent: handleEvent,
      onConnectionChange: (connected) => {
        streamConnected = connected
      },
    })

    const onVisibility = () => {
      if (document.visibilityState === 'visible') {
        syncAll()
      }
    }
    document.addEventListener('visibilitychange', onVisibility)

    // Calm fallback reconciliation only when the push stream is temporarily down
    // or to catch any out-of-band external updates while the window is visible.
    const fallbackTimer = window.setInterval(() => {
      if (document.visibilityState !== 'visible') return
      if (!streamConnected) {
        syncAll()
      } else {
        void callbacksRef.current.refreshScheduledTasks().catch(() => undefined)
      }
    }, FALLBACK_POLL_MS)

    return () => {
      disposed = true
      unsubscribe()
      document.removeEventListener('visibilitychange', onVisibility)
      window.clearInterval(fallbackTimer)
    }
  }, [activeIdRef, controllerRef])
}
