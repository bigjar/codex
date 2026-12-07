import { useCallback, useEffect, useRef, useState } from 'react'
import {
  settingsLocation,
  settingsRoute,
  type SettingsSection,
} from '../components/SettingsPage'
import type { WorkspaceUtility } from '../components/WorkspaceUtilities'
import { flushDrafts } from '../lib/drafts'

export type ManagementView = 'skills' | 'plugins' | 'scheduled'
export type WindowDestination =
  | ['thread', string]
  | ['project', string]
  | ['settings', SettingsSection]
  | ['management', ManagementView, string]

interface UseWindowNavigationOptions {
  workspaceId: string
  activeId: string | null
  loadingThread: boolean
  browserInputBusy: boolean
  workflowBusy: boolean
  onSelectThread: (id: string) => Promise<void>
  onNewThread: (projectId: string) => void
  onError: (message: string) => void
}

export function useWindowNavigation({
  workspaceId,
  activeId,
  loadingThread,
  browserInputBusy,
  workflowBusy,
  onSelectThread,
  onNewThread,
  onError,
}: UseWindowNavigationOptions) {
  const [settingsSection, setSettingsSection] = useState<SettingsSection | null>(settingsRoute)
  const [settingsVisited, setSettingsVisited] = useState(() => settingsRoute() !== null)
  const lastSettingsSection = useRef<SettingsSection>(settingsSection || 'general-settings')
  if (settingsSection) {
    lastSettingsSection.current = settingsSection
  }

  const [managementView, setManagementView] = useState<ManagementView | null>(null)
  const [managementProjectId, setManagementProjectId] = useState('default')
  const [utility, setUtility] = useState<WorkspaceUtility | null>(null)
  const [navigationReady, setNavigationReady] = useState(false)
  const [windowHistory, setWindowHistory] = useState<{ entries: string[]; index: number }>({
    entries: [],
    index: -1,
  })
  const [historyPending, setHistoryPending] = useState(false)

  const openSettings = useCallback(
    (
      section: SettingsSection = 'general-settings',
      method: 'pushState' | 'replaceState' = 'pushState',
    ) => {
      setUtility(null)
      setSettingsVisited(true)
      setSettingsSection(section)
      window.history[method](null, '', settingsLocation(section))
    },
    [],
  )

  const leaveSettings = useCallback((method: 'pushState' | 'replaceState' = 'pushState') => {
    setSettingsSection(null)
    if (window.location.pathname.startsWith('/settings')) {
      window.history[method](null, '', '/')
    }
  }, [])

  useEffect(() => {
    const onPopState = () => setSettingsSection(settingsRoute())
    window.addEventListener('popstate', onPopState)
    return () => window.removeEventListener('popstate', onPopState)
  }, [])

  const openManagement = useCallback(
    (view: ManagementView) => {
      leaveSettings()
      setManagementProjectId(workspaceId)
      setManagementView(view)
    },
    [leaveSettings, workspaceId],
  )

  const openUtility = useCallback(
    (tab: WorkspaceUtility) => {
      leaveSettings()
      setManagementView(null)
      setUtility(tab)
    },
    [leaveSettings],
  )

  useEffect(() => {
    setUtility(null)
  }, [workspaceId, activeId])

  const destination: WindowDestination = settingsSection
    ? ['settings', settingsSection]
    : managementView
      ? ['management', managementView, managementProjectId]
      : activeId
        ? ['thread', activeId]
        : ['project', workspaceId]

  const destinationKey = JSON.stringify(destination)
  const currentDestination = useRef(destinationKey)
  currentDestination.current = destinationKey

  useEffect(() => {
    if (!navigationReady || loadingThread) return
    setWindowHistory((history) => {
      if (history.entries[history.index] === destinationKey) return history
      const entries = [...history.entries.slice(0, history.index + 1), destinationKey].slice(-50)
      return { entries, index: entries.length - 1 }
    })
  }, [destinationKey, loadingThread, navigationReady])

  const navigationBusy = loadingThread || browserInputBusy || workflowBusy || historyPending

  const navigateWindow = useCallback(
    async (step: -1 | 1) => {
      const index = windowHistory.index + step
      const entry = windowHistory.entries[index]
      if (navigationBusy || !entry) return
      setHistoryPending(true)
      try {
        await flushDrafts()
        if (currentDestination.current !== destinationKey) return
        const target = JSON.parse(entry) as WindowDestination
        setWindowHistory({ ...windowHistory, index })
        if (target[0] === 'settings') {
          openSettings(target[1], 'replaceState')
          return
        }
        leaveSettings('replaceState')
        setUtility(null)
        setManagementView(null)
        if (target[0] === 'management') {
          setManagementProjectId(target[2])
          setManagementView(target[1])
        } else if (target[0] === 'project') {
          if (activeId || workspaceId !== target[1]) {
            onNewThread(target[1])
          }
        } else if (target[1] !== activeId) {
          await onSelectThread(target[1])
        }
      } catch (error) {
        onError(String(error))
      } finally {
        setHistoryPending(false)
      }
    },
    [
      activeId,
      destinationKey,
      leaveSettings,
      navigationBusy,
      onError,
      onNewThread,
      onSelectThread,
      openSettings,
      windowHistory,
      workspaceId,
    ],
  )

  return {
    settingsSection,
    settingsVisited,
    lastSettingsSection,
    openSettings,
    leaveSettings,
    managementView,
    setManagementView,
    managementProjectId,
    openManagement,
    utility,
    setUtility,
    openUtility,
    navigationReady,
    setNavigationReady,
    windowHistory,
    navigationBusy,
    navigateWindow,
  }
}
