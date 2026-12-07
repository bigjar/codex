import { ArrowDown, ArrowLeft, ArrowRight, PanelLeft, Sparkles } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useAppearance } from './components/AppearanceSettings'
import { AppOverlays } from './components/AppOverlays'
import { ApprovalCard } from './components/ApprovalCard'
import { AttachmentList } from './components/Attachments'
import { type Artifact } from './components/ArtifactViewer'
import { BrowserPanel } from './components/BrowserPanel'
import { Composer } from './components/Composer'
import { ComputerPanel } from './components/ComputerPanel'
import { ConversationRun } from './components/ConversationRun'
import { ConversationScrollbar } from './components/ConversationScrollbar'
import { FileEditor } from './components/FileEditor'
import { GitReview } from './components/GitReview'
import { Integrations } from './components/Integrations'
import { ChatWindowControls } from './components/KeyboardShortcutsSettings'
import { LocalEnvironmentEditor } from './components/LocalEnvironment'
import { McpAppsPanel } from './components/McpApps'
import { McpElicitationCard } from './components/McpElicitation'
import { MediaPanel } from './components/MediaPanel'
import { MessageActions } from './components/MessageActions'
import { MessageQueue } from './components/MessageQueue'
import { NavigationRail } from './components/NavigationRail'
import { UserMessageContent } from './components/PluginMention'
import { ProjectDirectories, projectApi, type Project } from './components/ProjectFiles'
import { RemoteHandoff } from './components/RemoteHandoff'
import { RunHistory } from './components/RunHistory'
import { UserQuestionCard } from './components/RunInteraction'
import { RuntimeOptions } from './components/RuntimeOptions'
import { ScheduledTaskList } from './components/ScheduledTaskList'
import { SessionWorkflows } from './components/SessionWorkflows'
import { SettingsPage, SettingsSidebar } from './components/SettingsPage'
import { Sidebar } from './components/Sidebar'
import { consumeProjectPermissionReset, markThreadOpened } from './components/ThreadActions'
import { ThreadPermissions } from './components/ThreadPermissions'
import { Trajectory } from './components/Trajectory'
import { Verification } from './components/Verification'
import { Welcome } from './components/Welcome'
import { WorkspaceHeader } from './components/WorkspaceHeader'
import { WorkspaceShell, type ShellHandle } from './components/WorkspaceShell'
import { type WorkspaceUtility } from './components/WorkspaceUtilities'
import { useConversationScroll } from './hooks/useConversationScroll'
import { useLiveSync } from './hooks/useLiveSync'
import { useProjectsState } from './hooks/useProjectsState'
import { useRunStream } from './hooks/useRunStream'
import { useScheduledTasksState } from './hooks/useScheduledTasksState'
import { useWindowNavigation } from './hooks/useWindowNavigation'
import { attachmentRefs, type AttachmentRef } from './lib/attachments'
import { openBrowserAddress } from './lib/browser-launcher'
import { useDesktopCommands } from './lib/desktop-commands'
import { devApi, devBody } from './lib/developer'
import { flushDrafts } from './lib/drafts'
import type { FileReference } from './lib/file-reference'
import { useGeneralPreferences } from './lib/general-preferences'
import { useProjectPlugins } from './lib/integrations'
import { defaultPermission } from './lib/project-permissions'
import { fetchThread, fetchThreads, followRun } from './lib/stream'
import {
  chatStorage,
  defaultOptions,
  formatThread,
  isCompactViewport,
} from './lib/thread-format'
import './settings.css'
import type {
  ConversationMessage,
  ExecutionMode,
  ModelInfo,
  RunOptions,
  Thread,
} from './types'

export default function App() {
  useAppearance()
  const { preferences: generalPreferences } = useGeneralPreferences()
  const autoPreviewRef = useRef(generalPreferences.autoPreview)
  autoPreviewRef.current = generalPreferences.autoPreview

  const [runOptions, setRunOptions] = useState<RunOptions>(() => ({
    ...defaultOptions,
    workspace_id: chatStorage().getItem('agent-project') || 'default',
  }))
  const [threads, setThreads] = useState<Thread[]>([])
  const [activeId, setActiveId] = useState<string | null>(null)
  const [messages, setMessages] = useState<ConversationMessage[]>([])
  const [loadingThread, setLoadingThread] = useState(false)
  const [workflowBusy, setWorkflowBusy] = useState(false)
  const [workflowEpoch, setWorkflowEpoch] = useState(0)
  const [view, setView] = useState<'chat' | 'trace'>('chat')
  const [error, setError] = useState('')
  const [modelInfo, setModelInfo] = useState<ModelInfo>({
    provider: '检测中',
    model: 'model',
    configured: false,
  })
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false)
  const [executionMode, setExecutionMode] = useState<ExecutionMode>('ptc')
  const [summaryCount, setSummaryCount] = useState(0)

  // Panel / dialog / file UI state
  const [projectDialog, setProjectDialog] = useState(false)
  const [searchOpen, setSearchOpen] = useState(false)
  const [sidebarCollapsed, setSidebarCollapsed] = useState(isCompactViewport)
  const [contentPanelOpen, setContentPanelOpen] = useState(false)
  const [contentChrome, setContentChrome] = useState(0)
  const [terminalOpen, setTerminalOpen] = useState(false)
  const [editorDirty, setEditorDirty] = useState(false)
  const [browserPanelOpen, setBrowserPanelOpen] = useState(false)
  const [computerPanelOpen, setComputerPanelOpen] = useState(false)
  const [browserPanelBusy, setBrowserInputBusy] = useState(false)
  const [newTabBusy, setNewTabBusy] = useState(false)
  const [globalVoiceTarget, setGlobalVoiceTarget] = useState<HTMLDivElement | null>(null)
  const [reference, setReference] = useState<{
    path?: string
    text?: string
    nonce: number
    attachments?: AttachmentRef[]
    replace?: boolean
  }>()
  const [artifactRequest, setArtifactRequest] = useState<{
    path: string
    nonce: number
    line?: number
    column?: number
  }>()
  const [searchFileRequest, setSearchFileRequest] = useState<{
    projectId: string
    path: string
    nonce: number
    line?: number
    column?: number
  }>()
  const [fileReviewRequest, setFileReviewRequest] = useState<{
    project: string
    thread: string | null
    path: string
    nonce: number
  } | null>(null)
  const [fileImage, setFileImage] = useState<{ owner: string; url: string; name: string }>()
  const [verifiedPreview, setVerifiedPreview] = useState<{
    owner: string
    name: string
    artifact?: Artifact
    text?: string
  }>()
  const [browserRequest, setBrowserRequest] = useState<{
    threadId: string | null
    nonce: number
    newTabId?: string
  }>()
  const [messageRetry, setMessageRetry] = useState<{
    message: ConversationMessage
    regenerate: boolean
  } | null>(null)
  const [pendingRetry, setPendingRetry] = useState<{
    threadId: string
    text: string
    attachments: AttachmentRef[]
  } | null>(null)

  const browserInputBusy = browserPanelBusy || newTabBusy

  const shellRef = useRef<ShellHandle>(null)
  const contentToggle = useRef<HTMLButtonElement>(null)
  const activeIdRef = useRef<string | null>(null)
  const browserRequestSeq = useRef(0)
  const browserAutoOpenRef = useRef(true)
  const newTabNavigation = useRef(false)
  const pendingBrowserThread = useRef<{ owner: string; id: string } | null>(null)
  const fileOpenSequence = useRef(0)
  const fileOpenOwner = useRef('')
  fileOpenOwner.current = JSON.stringify([runOptions.workspace_id, activeId])
  const currentFileImage = fileImage?.owner === fileOpenOwner.current ? fileImage : undefined
  const currentVerifiedPreview = verifiedPreview?.owner === fileOpenOwner.current ? verifiedPreview : undefined

  // Domain hooks
  const selectThreadRef = useRef<(id: string) => Promise<void>>(async () => {})
  const newThreadRef = useRef<(projectId?: string) => void>(() => {})
  const resetRunRef = useRef<() => void>(() => {})
  const resetScrollRef = useRef<() => void>(() => {})
  const snapToBottomRef = useRef<() => void>(() => {})

  const {
    projects,
    setProjects,
    projectsLoaded,
    setPermissionSelection,
    permissionSaving,
    permissionSaveRef,
    permissionContextRef,
    permissionMode,
    fullAccessApproved,
    refreshProjects,
    changePermission,
  } = useProjectsState({
    workspaceId: runOptions.workspace_id,
    activeIdRef,
    onError: setError,
    onThreadPermissionReset: (id) => {
      resetRunRef.current()
      void selectThreadRef.current(id)
    },
  })

  const {
    scheduledTasks,
    scheduleNotifications,
    scheduledTaskBusyId,
    scheduledTaskError,
    refreshScheduledTasks,
    toggleScheduledTask,
    removeScheduledTask,
    saveTask,
    cancelTask,
    markNoticeRead,
  } = useScheduledTasksState()

  const {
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
    setNavigationReady,
    windowHistory,
    navigationBusy,
    navigateWindow,
  } = useWindowNavigation({
    workspaceId: runOptions.workspace_id,
    activeId,
    loadingThread,
    browserInputBusy,
    workflowBusy,
    onSelectThread: (id) => selectThreadRef.current(id),
    onNewThread: (projectId) => newThreadRef.current(projectId),
    onError: setError,
  })

  const projectPlugins = useProjectPlugins(runOptions.workspace_id, managementView)

  const activate = useCallback((id: string | null) => {
    resetScrollRef.current()
    if (id) chatStorage().setItem('agent-thread', id)
    else chatStorage().removeItem('agent-thread')
    activeIdRef.current = id
    setActiveId(id)
  }, [])

  const refreshThreads = useCallback(async (signal?: AbortSignal) => {
    const items = await fetchThreads(signal)
    setThreads(items.map(formatThread))
  }, [])

  const {
    events,
    running,
    setRunning,
    inspectOnly,
    connection,
    setConnection,
    terminalReceived,
    liveStartedAt,
    setLiveStartedAt,
    approval,
    approvalBusy,
    question,
    questionBusy,
    elicitations,
    setElicitations,
    runIdRef,
    controllerRef,
    resetRun,
    onEvent,
    connectRun,
    run,
    submitVoiceTurn,
    cancelVoiceTurn,
    addInput,
    inspectRun,
    stopRun,
    decideApproval,
    submitQuestionAnswer,
  } = useRunStream({
    activeIdRef,
    shellRef,
    autoPreviewRef,
    browserAutoOpenRef,
    browserRequestSeq,
    onOptimisticUserMessage: () => snapToBottomRef.current(),
    permissionSaveRef,
    permissionContextRef,
    projectsLoaded,
    editorDirty,
    permissionMode,
    fullAccessApproved,
    executionMode,
    runOptions,
    setRunOptions,
    setModelInfo,
    setExecutionMode,
    setPermissionSelection,
    setMessages,
    setThreads,
    setSummaryCount,
    setError,
    setView,
    setComputerPanelOpen,
    setArtifactRequest,
    setBrowserRequest,
    activate,
    refreshThreads,
    refreshScheduledTasks,
  })
  resetRunRef.current = resetRun

  const {
    conversationRef,
    conversationContentRef,
    followBottomRef,
    showJumpToBottom,
    setShowJumpToBottom,
    resetScroll,
    handleConversationScroll,
    jumpToBottom,
  } = useConversationScroll({
    activeId,
    view,
    messageCount: messages.length,
    events,
    running,
  })
  resetScrollRef.current = resetScroll
  snapToBottomRef.current = () => {
    followBottomRef.current = true
    setShowJumpToBottom(false)
  }

  useEffect(() => {
    chatStorage().setItem('agent-project', runOptions.workspace_id)
  }, [runOptions.workspace_id])

  useEffect(() => {
    const open = () => {
      const modal = document.querySelector('dialog[open],.project-overlay')
      if (!modal || modal.classList.contains('command-search')) setSearchOpen(true)
    }
    window.addEventListener('nexus:search-chats', open)
    return () => window.removeEventListener('nexus:search-chats', open)
  }, [])

  useEffect(() => {
    return () => {
      if (fileImage) URL.revokeObjectURL(fileImage.url)
    }
  }, [fileImage])

  useEffect(() => {
    fileOpenSequence.current++
    setFileImage(undefined)
    setVerifiedPreview(undefined)
  }, [runOptions.workspace_id, activeId])

  useEffect(() => {
    const query = window.matchMedia('(max-width: 820px)')
    const adapt = () => {
      if (!window.workbenchDesktop && query.matches) setSidebarCollapsed(true)
    }
    query.addEventListener('change', adapt)
    return () => query.removeEventListener('change', adapt)
  }, [])

  useEffect(
    () =>
      window.workbenchDesktop?.onOpenProject(() => {
        if (!browserInputBusy && !loadingThread) setProjectDialog(true)
      }),
    [browserInputBusy, loadingThread],
  )

  useEffect(
    () =>
      window.workbenchDesktop?.onBeforeQuit?.(async () => {
        try {
          await flushDrafts()
          return true
        } catch {
          return false
        }
      }),
    [],
  )

  const previouslyRunning = useRef(false)
  useEffect(() => {
    const completed = previouslyRunning.current && !running
    previouslyRunning.current = running
    if (completed && activeId && document.visibilityState === 'visible') {
      void markThreadOpened(activeId)
        .then(() => refreshThreads())
        .catch(() => {})
    }
  }, [running, activeId, refreshThreads])

  useEffect(() => {
    let active = true
    const healthRequest = fetch('/api/health')
      .then((response) => response.json())
      .then((payload) => {
        if (active) setModelInfo(payload.model as ModelInfo)
      })
      .catch(() => {
        if (active) setModelInfo({ provider: '后端离线', model: 'model', configured: false })
      })
    const threadRequest = refreshThreads().catch(() => undefined)
    const scheduledTaskRequest = refreshScheduledTasks().catch(() => undefined)
    void Promise.allSettled([healthRequest, threadRequest, scheduledTaskRequest])
    return () => {
      active = false
    }
  }, [refreshScheduledTasks, refreshThreads])

  useLiveSync({
    activeIdRef,
    controllerRef,
    refreshThreads,
    refreshProjects,
    refreshScheduledTasks,
    onActiveRunDetected: (threadId, runId) => {
      if (activeIdRef.current !== threadId) return
      void connectRun(runId, false)
    },
    onMessagesSynced: setMessages,
  })

  useEffect(() => {
    if (!pendingRetry || pendingRetry.threadId !== activeId || loadingThread || running) return
    const pending = pendingRetry
    setPendingRetry(null)
    void run(pending.text, undefined, undefined, pending.attachments).then((accepted) => {
      if (!accepted && activeIdRef.current === pending.threadId) {
        setReference({
          text: pending.text,
          attachments: pending.attachments,
          replace: true,
          nonce: Date.now(),
        })
      }
    })
    // Run only once after the fork's real scope/options have rendered. Reload never replays it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pendingRetry, activeId, loadingThread, running])

  const prepareMessageRetry = (message: ConversationMessage, regenerate: boolean) => {
    const user =
      message.role === 'user'
        ? message
        : messages.find((item) => item.role === 'user' && item.run_id === message.run_id)
    if (user?.run_id) setMessageRetry({ message: user, regenerate })
  }

  const selectThread = async (id: string) => {
    setPendingRetry(null)
    setManagementView(null)
    if (
      (id === activeIdRef.current && controllerRef.current && !controllerRef.current.signal.aborted) ||
      browserInputBusy
    ) {
      return
    }
    const resetPermissions = consumeProjectPermissionReset(id)
    resetRun()
    setRunning(false)
    activate(id)
    setMessages([])
    setLoadingThread(true)
    const controller = new AbortController()
    controllerRef.current = controller
    try {
      const detail = await fetchThread(id, controller.signal)
      if (activeIdRef.current === id) {
        void markThreadOpened(id)
          .then(() => refreshThreads())
          .catch(() => {})
        setPermissionSelection(
          resetPermissions
            ? { ...defaultPermission, projectId: detail.thread.workspace_id || 'default' }
            : null,
        )
        setRunOptions(
          detail.run_options ?? {
            ...defaultOptions,
            workspace_id: detail.thread.workspace_id || 'default',
          },
        )
        setMessages(detail.messages)
        setSummaryCount(detail.memory.summary_count)
        if (detail.active_run) {
          setRunning(true)
          runIdRef.current = detail.active_run.id
          const start = Date.parse(detail.active_run.created_at)
          setLiveStartedAt(Number.isFinite(start) ? start : Date.now())
          void followRun(
            detail.active_run.id,
            (event) => {
              if (
                controllerRef.current === controller &&
                activeIdRef.current === id &&
                !controller.signal.aborted
              ) {
                onEvent(event)
              }
            },
            controller.signal,
            -1,
            (state) => {
              if (controllerRef.current === controller) setConnection(state)
            },
          )
            .then(() => {
              if (controllerRef.current === controller) {
                setRunning(false)
                controllerRef.current = null
              }
              void refreshThreads()
            })
            .catch((err) => {
              if (controllerRef.current === controller && !controller.signal.aborted) {
                setError(String(err))
              }
            })
        }
      }
    } catch (caught) {
      if (!controller.signal.aborted) {
        setError(caught instanceof Error ? caught.message : '无法读取对话历史')
      }
    } finally {
      if (activeIdRef.current === id) setLoadingThread(false)
      if (controllerRef.current === controller && !runIdRef.current) controllerRef.current = null
    }
  }
  selectThreadRef.current = selectThread

  const newThread = (projectId: string = runOptions.workspace_id) => {
    setPendingRetry(null)
    setManagementView(null)
    if (browserInputBusy) return
    setRunOptions({ ...defaultOptions, workspace_id: projectId })
    setReference(undefined)
    setView('chat')
    controllerRef.current?.abort()
    setRunning(false)
    setLoadingThread(false)
    setPermissionSelection(null)
    setExecutionMode('ptc')
    activate(null)
    setMessages([])
    setSummaryCount(0)
    resetRun()
  }
  newThreadRef.current = newThread

  const newProjectless = async (detached = false) => {
    if (!detached && (browserInputBusy || loadingThread || editorDirty)) {
      throw Error('请先结束当前面板操作或保存文件草稿')
    }
    if (!detached) await flushDrafts()
    const project = (await projectApi('/projectless', { method: 'POST' })) as Project
    setProjects((current) => [...current, project])
    if (!detached) newThread(project.id)
    const id = `thread-${crypto.randomUUID()}`
    const response = await fetch('/api/threads', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ id, workspace_id: project.id }),
    })
    const thread = await response.json()
    if (!response.ok) throw Error(thread.detail || '无法创建无项目聊天')
    if (!detached) activate(id)
    setThreads((current) => [formatThread(thread), ...current])
    return id
  }

  useEffect(() => {
    let live = true
    void (async () => {
      const requested = new URLSearchParams(location.search).get('thread')
      if (requested) {
        await selectThreadRef.current(requested)
        return
      }
      const info = await window.workbenchDesktop?.getInfo()
      if (!live) return
      if (info?.initialThread) {
        await selectThreadRef.current(info.initialThread)
        return
      }
      if (info?.windowMode === 'quick') {
        await newProjectless()
        return
      }
      const last = chatStorage().getItem('agent-thread')
      if (last) await selectThreadRef.current(last)
    })()
      .catch((err) => {
        if (live) setError(String(err))
      })
      .finally(() => {
        if (live) setNavigationReady(true)
      })
    return () => {
      live = false
      controllerRef.current?.abort()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(
    () => window.workbenchDesktop?.onOpenThread?.((id) => void selectThreadRef.current(id)),
    [],
  )

  const ensureVoiceThread = async () => {
    if (activeIdRef.current) {
      requestAnimationFrame(() => window.dispatchEvent(new Event('nexus:start-voice')))
      return activeIdRef.current
    }
    const id = `thread-${crypto.randomUUID()}`
    const response = await fetch('/api/threads', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ id, workspace_id: runOptions.workspace_id }),
    })
    const thread = await response.json()
    if (!response.ok) throw Error(thread.detail || '无法创建聊天')
    activate(id)
    setThreads((current) => [formatThread(thread), ...current.filter((t) => t.id !== id)])
    requestAnimationFrame(() =>
      requestAnimationFrame(() => window.dispatchEvent(new Event('nexus:start-voice'))),
    )
    return id
  }

  const navigateNewTab = async (url: string, newTabId: string) => {
    if (newTabNavigation.current || browserInputBusy || running || loadingThread || workflowBusy) {
      throw Error('请等待当前操作结束')
    }
    const projectId = runOptions.workspace_id
    const owner = fileOpenOwner.current
    const originalThread = activeIdRef.current
    const isCurrent = () => fileOpenOwner.current === owner && activeIdRef.current === originalThread
    newTabNavigation.current = true
    setNewTabBusy(true)
    try {
      let id = originalThread
      if (!id) {
        await flushDrafts()
        if (!isCurrent()) return
        if (pendingBrowserThread.current?.owner === owner) {
          id = pendingBrowserThread.current.id
        } else {
          id = `thread-${crypto.randomUUID()}`
          const response = await fetch('/api/threads', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ id, workspace_id: projectId }),
          })
          const thread = await response.json()
          if (!response.ok) throw Error(thread.detail || '无法创建聊天')
          const item = formatThread(thread)
          setThreads((current) => [item, ...current.filter((t) => t.id !== item.id)])
          pendingBrowserThread.current = { owner, id }
        }
      }
      if (!isCurrent()) return
      await openBrowserAddress(projectId, id, url)
      if (!isCurrent()) return
      if (!originalThread) {
        pendingBrowserThread.current = null
        activate(id)
      }
      setBrowserRequest({
        threadId: id,
        nonce: ++browserRequestSeq.current,
        newTabId: originalThread ? newTabId : undefined,
      })
    } finally {
      newTabNavigation.current = false
      setNewTabBusy(false)
    }
  }

  useDesktopCommands((command) => {
    void (async () => {
      if (command.command === 'new-chat') {
        newThread()
        return
      }
      if (command.command === 'search') {
        leaveSettings()
        setManagementView(null)
        window.dispatchEvent(new Event('nexus:search-chats'))
        return
      }
      if (command.command === 'terminal') {
        shellRef.current?.open('terminal')
        return
      }
      if (command.command === 'voice') {
        await ensureVoiceThread()
        return
      }
      if (command.command === 'appshot') {
        const quick = command.appshotDestination === 'quick'
        const id = quick
          ? await newProjectless(true)
          : command.appshotDestination === 'new' || !activeIdRef.current
            ? await newProjectless()
            : activeIdRef.current
        const project = (await fetchThread(id)).thread.workspace_id || runOptions.workspace_id
        const call = async (action: string, body: unknown) => {
          const response = await fetch(`/api/computer/${encodeURIComponent(id)}/${action}`, {
            method: 'POST',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ workspace_id: project, ...(body as object) }),
          })
          const value = await response.json()
          if (!response.ok) throw Error(value.detail || '前台画面采集失败')
          return value
        }
        try {
          const inspected = await call('frontmost', {})
          const snapshot = inspected.result || inspected
          const ref = await call('reference', {
            app_id: snapshot.app_id,
            window_id: snapshot.window_id,
            revision: snapshot.revision,
          })
          if (quick) {
            const scope = { projectId: project, threadId: id }
            const prior = await devApi(scope, 'drafts/composer')
            const data = {
              ...(prior.data || {}),
              text: prior.data?.text ? `${prior.data.text}\n${ref.context}` : ref.context,
              plugins: prior.data?.plugins || [],
              attachments: [...(prior.data?.attachments || []), ...attachmentRefs(ref.attachments)],
            }
            await devApi(scope, 'drafts/composer', {
              ...devBody(scope, { root: prior.root, revision: prior.revision, data }),
              method: 'PUT',
            })
            await window.workbenchDesktop?.openChatWindow?.({ mode: 'quick', threadId: id })
          } else {
            setReference({
              text: ref.context,
              attachments: attachmentRefs(ref.attachments),
              nonce: Date.now(),
            })
          }
        } catch (err) {
          if (quick) await window.workbenchDesktop?.openChatWindow?.({ mode: 'quick', threadId: id })
          else setComputerPanelOpen(true)
          throw err
        } finally {
          if (!quick) await window.workbenchDesktop?.showWindow?.()
        }
      }
    })().catch((err) => setError(String(err)))
  })

  useEffect(() => {
    const open = (event: Event) => {
      const detail = (event as CustomEvent<string | { threadId: string }>).detail
      const id = typeof detail === 'string' ? detail : detail?.threadId
      if (id) void selectThreadRef.current(id)
    }
    window.addEventListener('nexus:voice-open-thread', open)
    return () => window.removeEventListener('nexus:voice-open-thread', open)
  }, [])

  const developerPending = runOptions.isolation === 'worktree' && !runOptions.workspace

  useEffect(() => {
    const receive = (event: Event) => {
      const detail = (
        event as CustomEvent<{
          projectId: string
          threadId: string | null
          text: string
          attachments?: AttachmentRef[]
        }>
      ).detail
      if (detail?.projectId === runOptions.workspace_id && detail.threadId === activeIdRef.current) {
        setReference({ text: detail.text, attachments: detail.attachments, nonce: Date.now() })
      }
    }
    window.addEventListener('nexus:artifact-annotation', receive)
    return () => window.removeEventListener('nexus:artifact-annotation', receive)
  }, [runOptions.workspace_id])

  useEffect(() => {
    if (!searchFileRequest) return
    if (searchFileRequest.projectId !== runOptions.workspace_id) {
      setSearchFileRequest(undefined)
      return
    }
    if (loadingThread) return
    setArtifactRequest(searchFileRequest)
    shellRef.current?.open('editor')
    setSearchFileRequest(undefined)
  }, [searchFileRequest, runOptions.workspace_id, loadingThread])

  const openChatFile = useCallback(
    async (fileRef: FileReference) => {
      if (editorDirty) {
        setError('请先保存或关闭当前文件草稿，再打开交付文件。')
        return
      }
      const owner = fileOpenOwner.current
      const sequence = ++fileOpenSequence.current
      const query = {
        path: fileRef.path,
        ...(fileRef.runId ? { run_id: fileRef.runId } : {}),
        ...(fileRef.verifiedSha256 ? { verified_sha256: fileRef.verifiedSha256 } : {}),
      }
      const scope = { projectId: runOptions.workspace_id, threadId: activeId }
      const isCurrent = () => fileOpenOwner.current === owner && sequence === fileOpenSequence.current
      try {
        const target = await devApi(scope, 'file-target', undefined, query)
        if (!isCurrent()) return
        if (fileRef.download || target.kind === 'binary' || target.kind === 'image') {
          const file = await devApi(scope, 'file-download', undefined, {
            ...query,
            version: target.version,
          })
          if (!isCurrent()) return
          const bytes = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0))
          const url = URL.createObjectURL(new Blob([bytes], { type: file.mime_type }))
          if (target.kind === 'image' && !fileRef.download) {
            setFileImage({ owner, url, name: file.name })
          } else {
            const anchor = document.createElement('a')
            anchor.href = url
            anchor.download = file.name
            anchor.click()
            setTimeout(() => URL.revokeObjectURL(url), 1000)
          }
        } else if (fileRef.verifiedSha256) {
          const artifact = target.kind === 'artifact'
          const data = await devApi(scope, artifact ? 'artifacts' : 'files', undefined, { path: target.path })
          if (!isCurrent()) return
          if (data.version !== fileRef.verifiedSha256) throw Error('文件已变化，请刷新验收记录后再打开。')
          setVerifiedPreview({ owner, name: target.name, ...(artifact ? { artifact: data } : { text: data.content }) })
        } else {
          setArtifactRequest({
            path: target.path,
            line: fileRef.line,
            column: fileRef.column,
            nonce: performance.now(),
          })
          shellRef.current?.open('editor')
        }
      } catch (caught) {
        if (isCurrent()) setError(`无法打开交付文件：${String(caught)}`)
      }
    },
    [runOptions.workspace_id, activeId, editorDirty],
  )

  const currentProject = projects.find((project) => project.id === runOptions.workspace_id)
  const selectedVariant =
    runOptions.model && runOptions.model !== modelInfo.model
      ? modelInfo.variants?.find((model) => model.model === runOptions.model)
      : undefined
  const selectedSupportsImages = selectedVariant?.supports_images ?? modelInfo.supports_images
  const latestMessage = messages.at(-1)
  const predictionSourceRunId =
    latestMessage?.role === 'assistant' && latestMessage.content.trim()
      ? latestMessage.run_id
      : undefined
  const activeTitle = threads.find((thread) => thread.id === activeId)?.title
  const showConversation = Boolean(activeId || messages.length || running || error)
  const joinedChrome = Boolean(contentChrome) && !managementView && !settingsSection
  const sidebarVisible = !sidebarCollapsed && managementView !== 'scheduled' && !settingsSection
  const contentAnchor = () =>
    contentPanelOpen
      ? document.querySelector<HTMLButtonElement>(
          '.shell-pane--content button[aria-label="新建标签页"]',
        )
      : contentToggle.current
  const contentLabel = contentPanelOpen ? '隐藏内容面板' : '显示内容面板'
  const dirtyFileNotice = editorDirty ? (
    <div className="dev-notice">
      当前聊天有未保存文件，保存或关闭草稿后可发送任务。
      <button onClick={() => shellRef.current?.open('editor')}>返回文件</button>
    </div>
  ) : null

  const utilityContent = (tab: WorkspaceUtility) => {
    if (tab === 'task') {
      return (
        <>
          <ThreadPermissions key={activeId || 'new'} threadId={activeId} />
          <RuntimeOptions
            embedded
            key={`settings:${projects.map((p) => p.id).join()}:${JSON.stringify([
              modelInfo.model,
              modelInfo.variants,
              modelInfo.agent_model_selection,
            ])}`}
            projectless={currentProject?.projectless}
            value={runOptions}
            onChange={setRunOptions}
            running={running}
            bound={messages.length > 0}
          />
          <div className="composer-task-mode">
            <strong>工具执行方式</strong>
            <p>直接调用工具，或使用受限程序编排多步工具；两者沿用当前权限和审批。</p>
            <button
              type="button"
              className="mode-button"
              disabled={running}
              onClick={() => setExecutionMode(executionMode === 'ptc' ? 'native' : 'ptc')}
            >
              <Sparkles size={15} />
              {executionMode === 'ptc' ? 'PTC 程序调用' : '原生工具调用'}
            </button>
          </div>
        </>
      )
    }
    if (tab === 'project') {
      return currentProject ? (
        <ProjectDirectories
          embedded
          key={currentProject.id}
          project={currentProject}
          onChanged={async (changed) => {
            await refreshProjects()
            if (changed) {
              newThread(currentProject.id)
              setWorkflowEpoch((v) => v + 1)
            }
          }}
          disabled={running || loadingThread || editorDirty}
        />
      ) : (
        <p>请先打开项目文件夹。</p>
      )
    }
    if (tab === 'environment') {
      return (
        <LocalEnvironmentEditor
          embedded
          key={runOptions.workspace_id + activeId}
          scope={{ projectId: runOptions.workspace_id, threadId: activeId }}
          disabled={running || loadingThread || editorDirty}
        />
      )
    }
    if (tab === 'history') {
      return (
        <RunHistory
          embedded
          visible={utility === 'history'}
          threadId={activeId}
          running={running}
          onFollow={(id, resume) => {
            setUtility(null)
            void connectRun(id, resume)
          }}
          onInspect={(id) => {
            setUtility(null)
            void inspectRun(id)
          }}
        />
      )
    }
    if (tab === 'workflow') {
      return (
        <>
          <ChatWindowControls threadId={activeId} />
          {activeId ? (
            <SessionWorkflows
              embedded
              key={activeId + workflowEpoch}
              threadId={activeId}
              isolation={runOptions.isolation === 'worktree' ? 'worktree' : 'shared'}
              onCompact={async () => {
                setUtility(null)
                await run('压缩当前会话上下文，保留原始运行和证据。', undefined, 'compact')
              }}
              disabled={running || loadingThread || editorDirty || browserInputBusy}
              onBusy={setWorkflowBusy}
              onChanged={async (id) => {
                await refreshThreads()
                if (activeIdRef.current === activeId) {
                  resetRun()
                  await selectThread(id)
                  setUtility(null)
                  setWorkflowEpoch((value) => value + 1)
                }
              }}
            />
          ) : (
            <p>创建聊天后可使用会话操作。</p>
          )}
        </>
      )
    }
    if (tab === 'remote') {
      return activeId ? (
        <RemoteHandoff
          embedded
          key={activeId}
          threadId={activeId}
          disabled={running || loadingThread || editorDirty || browserInputBusy}
          onBusy={setWorkflowBusy}
        />
      ) : (
        <p>创建聊天后可预览远程交接。</p>
      )
    }
    return (
      <MediaPanel
        embedded
        visible={utility === 'media'}
        key={runOptions.workspace_id + activeId}
        projectId={runOptions.workspace_id}
        threadId={activeId}
        disabled={browserInputBusy || running || loadingThread || workflowBusy}
        onTranscript={(text) => setReference({ text, nonce: Date.now() })}
        onReference={(text, attachments) => setReference({ text, attachments, nonce: Date.now() })}
        assistantText={
          [...messages].reverse().find((message) => message.role === 'assistant')?.content
        }
      />
    )
  }

  return (
    <main
      className={`app-shell${sidebarVisible ? ' app-shell--project-sidebar' : ''}`}
      data-summary-count={summaryCount}
    >
      <div className="window-titlebar-drag" aria-hidden="true" />
      <nav className="window-navigation" aria-label="窗口导航">
        <button
          type="button"
          className="icon-button"
          aria-label="后退"
          title="后退"
          disabled={navigationBusy || windowHistory.index < 1}
          onClick={() => void navigateWindow(-1)}
        >
          <ArrowLeft size={15} />
        </button>
        <button
          type="button"
          className="icon-button"
          aria-label="前进"
          title="前进"
          disabled={navigationBusy || windowHistory.index >= windowHistory.entries.length - 1}
          onClick={() => void navigateWindow(1)}
        >
          <ArrowRight size={15} />
        </button>
        {managementView !== 'scheduled' && !settingsSection ? (
          <button
            type="button"
            className="workspace-sidebar-toggle icon-button"
            data-app-shell-sidebar-trigger
            aria-label={sidebarCollapsed ? '显示侧边栏' : '隐藏侧边栏'}
            title={sidebarCollapsed ? '显示侧边栏' : '隐藏侧边栏'}
            aria-expanded={!sidebarCollapsed}
            aria-controls="app-shell-sidebar"
            onClick={() => setSidebarCollapsed((value) => !value)}
          >
            <PanelLeft size={15} />
          </button>
        ) : null}
      </nav>
      <NavigationRail
        unreadNotices={scheduleNotifications.filter((n) => !n.read && !n.resolved).length}
        active={settingsSection ? 'settings' : managementView || 'projects'}
        onSettings={() => openSettings()}
        onManagement={openManagement}
        onProjects={() => {
          leaveSettings()
          setManagementView(null)
          if (isCompactViewport()) setSidebarCollapsed(managementView ? false : !sidebarCollapsed)
        }}
      />
      {settingsSection ? (
        <SettingsSidebar
          section={settingsSection}
          onSection={openSettings}
          onBack={() => leaveSettings()}
        />
      ) : null}
      <div style={{ display: settingsSection || managementView === 'scheduled' ? 'none' : 'contents' }}>
        <Sidebar
          managementView={managementView}
          onManagement={openManagement}
          projects={projects}
          projectId={runOptions.workspace_id}
          busy={loadingThread || browserInputBusy || workflowBusy}
          onProject={(id) => newThread(id)}
          onSearch={() => setSearchOpen(true)}
          onOpenProject={() => setProjectDialog(true)}
          onCloseProject={(id) => {
            void projectApi('/' + id, { method: 'DELETE' })
              .then(async () => {
                await refreshProjects()
                if (id === runOptions.workspace_id) {
                  newThread(projects.find((p) => p.id !== id && !p.closed)?.id || 'default')
                }
              })
              .catch((err) => setError(String(err)))
          }}
          onProjectsChanged={async () => {
            await Promise.all([refreshProjects(), refreshThreads()])
          }}
          onArchived={(id) => {
            if (id === runOptions.workspace_id) newThread(id)
          }}
          onThreadArchived={(id) => {
            if (id === activeId) newThread()
          }}
          threads={threads}
          activeId={activeId}
          onSelect={(id) => {
            void selectThread(id)
          }}
          onNew={() => newThread()}
          onNewProjectless={() => void newProjectless().catch((err) => setError(String(err)))}
          collapsed={sidebarCollapsed}
          onCollapse={() => setSidebarCollapsed((value) => !value)}
        />
      </div>
      <section
        className={`workspace${joinedChrome ? ' workspace--joined-chrome' : ''}${
          joinedChrome && contentChrome < 0 ? ' workspace--chrome-left' : ''
        }`}
        style={
          joinedChrome
            ? ({ '--content-chrome-width': `${Math.abs(contentChrome)}px` } as React.CSSProperties)
            : undefined
        }
      >
        <WorkspaceHeader
          hidden={Boolean(settingsSection)}
          managementView={managementView}
          onExitManagement={() => setManagementView(null)}
          workspaceId={runOptions.workspace_id}
          projectName={currentProject?.name || runOptions.workspace_id}
          activeId={activeId}
          activeTitle={activeTitle}
          messages={messages}
          events={events}
          loadingThread={loadingThread}
          browserInputBusy={browserInputBusy}
          workflowBusy={workflowBusy}
          running={running}
          editorDirty={editorDirty}
          developerPending={developerPending}
          browserPanelOpen={browserPanelOpen}
          terminalOpen={terminalOpen}
          contentPanelOpen={contentPanelOpen}
          contentLabel={contentLabel}
          view={view}
          shellRef={shellRef}
          browserAutoOpenRef={browserAutoOpenRef}
          contentToggleRef={contentToggle}
          contentAnchor={contentAnchor}
          onOpenUtility={openUtility}
          onOpenManagement={openManagement}
          onToggleComputerPanel={() => setComputerPanelOpen((value) => !value)}
          onCloseComputerPanel={() => setComputerPanelOpen(false)}
          onSetView={setView}
        />
        <div className="workspace-global-voice" ref={setGlobalVoiceTarget} />
        <div className={`workspace-surface ${settingsSection ? 'workspace-surface--settings' : ''}`}>
          {settingsVisited ? (
            <div hidden={!settingsSection} className="settings-page-host">
              <SettingsPage
                visible={Boolean(settingsSection)}
                section={settingsSection || lastSettingsSection.current}
                modelInfo={modelInfo}
                onModelSettings={() => setModelSettingsOpen(true)}
                scope={{ projectId: runOptions.workspace_id, threadId: activeId }}
                onHistoryReferenced={(scope) => {
                  if (
                    scope.projectId === runOptions.workspace_id &&
                    scope.threadId === activeIdRef.current
                  ) {
                    leaveSettings()
                  }
                }}
              />
            </div>
          ) : null}
          {!settingsSection && managementView && managementView !== 'scheduled' ? (
            <Integrations
              key={managementView + managementProjectId}
              page={managementView}
              projectLocked={loadingThread}
              projectId={managementProjectId}
              projects={projects}
              onPage={setManagementView}
            />
          ) : null}
          {!settingsSection && managementView === 'scheduled' ? (
            <ScheduledTaskList
              threadId={activeId}
              projectId={runOptions.workspace_id}
              threads={threads}
              notices={scheduleNotifications}
              onOpen={(id) => {
                setManagementView(null)
                void selectThread(id)
              }}
              onRead={(notice) => void markNoticeRead(notice)}
              onCancel={(task) => void cancelTask(task)}
              onSave={saveTask}
              tasks={scheduledTasks}
              busyId={scheduledTaskBusyId}
              error={scheduledTaskError}
              onToggle={(task) => void toggleScheduledTask(task)}
              onDelete={(task) => void removeScheduledTask(task)}
              onConversation={() => setManagementView(null)}
            />
          ) : null}
          <div style={{ display: settingsSection || managementView ? 'none' : 'contents' }}>
            {!joinedChrome ? dirtyFileNotice : null}
            <WorkspaceShell
              apps={(visible) => (
                <McpAppsPanel
                  visible={visible}
                  projectId={runOptions.workspace_id}
                  threadId={activeId}
                  onRun={(rid) => {
                    if (runIdRef.current === rid && controllerRef.current) return
                    void connectRun(rid, false)
                  }}
                />
              )}
              key={JSON.stringify([runOptions.workspace_id, activeId, workflowEpoch])}
              ref={shellRef}
              projectId={runOptions.workspace_id}
              threadId={activeId}
              disabled={running || loadingThread || workflowBusy}
              terminalDisabled={developerPending}
              editorDirty={editorDirty}
              browserRequest={browserRequest}
              onNavigateNewTab={navigateNewTab}
              onBrowserRequestHandled={(nonce) =>
                setBrowserRequest((value) => (value?.nonce === nonce ? undefined : value))
              }
              onBrowserClose={() => {
                browserAutoOpenRef.current = false
                setBrowserPanelOpen(false)
              }}
              onBrowserVisibility={setBrowserPanelOpen}
              onContentOpen={setContentPanelOpen}
              onContentChrome={setContentChrome}
              onTerminalOpen={setTerminalOpen}
              onReference={(text) => {
                setReference({ text, nonce: Date.now() })
                setView('chat')
              }}
              editor={(visible) =>
                currentProject && !loadingThread ? (
                  <FileEditor
                    openRequest={artifactRequest}
                    key={currentProject.id + activeId + workflowEpoch}
                    project={currentProject}
                    threadId={activeId}
                    visible={visible && !developerPending}
                    disabled={running || loadingThread || workflowBusy}
                    onDirty={setEditorDirty}
                    onReview={(path) => {
                      setFileReviewRequest({
                        project: runOptions.workspace_id,
                        thread: activeId,
                        path: path || '',
                        nonce: Date.now(),
                      })
                      shellRef.current?.open('review')
                    }}
                    onReference={(path) => {
                      setReference({ path, nonce: Date.now() })
                      setView('chat')
                    }}
                  />
                ) : (
                  <p>请先打开项目文件夹。</p>
                )
              }
              review={
                developerPending ? (
                  <div className="dev-empty">独立工作目录将在首次任务启动时创建。</div>
                ) : (
                  <GitReview
                    openRequest={
                      fileReviewRequest?.project === runOptions.workspace_id &&
                      fileReviewRequest.thread === activeId
                        ? fileReviewRequest
                        : undefined
                    }
                    key={runOptions.workspace_id + activeId}
                    projectId={runOptions.workspace_id}
                    threadId={activeId}
                    disabled={running || loadingThread || editorDirty}
                    lastDelivery={[...messages].reverse().find((message) => message.delivery)?.delivery}
                    onOpenFile={(path, root) => {
                      const folder = currentProject?.folders?.find((f) => f.path === root)
                      const relative =
                        root === currentProject?.path || !folder
                          ? path
                          : `@root/${folder.id}/${path}`
                      setArtifactRequest({ path: relative, nonce: Date.now() })
                      shellRef.current?.open('editor')
                    }}
                    onReview={(text) => {
                      setReference({ text, nonce: Date.now() })
                      setView('chat')
                    }}
                  />
                )
              }
              browser={(expanded, onExpandedChange, visible) => (
                <BrowserPanel
                  visible={visible}
                  expanded={expanded}
                  onExpandedChange={onExpandedChange}
                  supportsImages={selectedSupportsImages === true}
                  onReference={(text, attachments) => {
                    setReference({ text, attachments, nonce: Date.now() })
                    setView('chat')
                  }}
                  key={JSON.stringify([runOptions.workspace_id, activeId])}
                  threadId={activeId}
                  workspaceId={runOptions.workspace_id}
                  running={running}
                  onClose={() => {
                    browserAutoOpenRef.current = false
                    setBrowserPanelOpen(false)
                    shellRef.current?.hideBrowser()
                  }}
                  onInputBusy={setBrowserInputBusy}
                />
              )}
            >
              <div className={`workspace-panels ${computerPanelOpen ? 'workspace-panels--browser' : ''}`}>
                <div className={`workspace-body ${!showConversation ? 'workspace-body--new' : ''}`}>
                  {joinedChrome ? dirtyFileNotice : null}
                  {view === 'trace' ? (
                    <Trajectory
                      key={activeId}
                      messages={inspectOnly ? [] : messages}
                      events={events}
                      running={running}
                    />
                  ) : (
                    <div className="conversation-shell">
                      <div
                        className="conversation"
                        id="conversation-viewport"
                        ref={conversationRef}
                        onScroll={handleConversationScroll}
                      >
                        {showConversation ? (
                          <div className="conversation-content" ref={conversationContentRef}>
                            {loadingThread ? (
                              <div className="history-loading">正在恢复 SQLite 对话记录…</div>
                            ) : null}
                            {messages.map((message) =>
                              message.role === 'user' ? (
                                <article
                                  className="user-message"
                                  aria-label="用户消息"
                                  key={message.id}
                                >
                                  <div className="user-message-bubble">
                                    <UserMessageContent content={message.content} />
                                  </div>
                                  {message.attachments?.length ? (
                                    <AttachmentList
                                      scope={{
                                        projectId: runOptions.workspace_id,
                                        threadId: activeId,
                                      }}
                                      items={message.attachments}
                                    />
                                  ) : null}
                                  <MessageActions
                                    key={JSON.stringify([
                                      runOptions.workspace_id,
                                      activeId,
                                      message.id,
                                    ])}
                                    role="user"
                                    content={message.content}
                                    createdAt={message.created_at}
                                    retryDisabled={
                                      running ||
                                      loadingThread ||
                                      workflowBusy ||
                                      editorDirty ||
                                      !message.run_id
                                    }
                                    onRetry={() => prepareMessageRetry(message, false)}
                                  />
                                </article>
                              ) : (
                                <article
                                  className="assistant-message assistant-message--history"
                                  key={message.id}
                                >
                                  <ConversationRun
                                    scope={{
                                      projectId: runOptions.workspace_id,
                                      threadId: activeId,
                                    }}
                                    trace={message.run_trace}
                                    elapsedMs={message.elapsed_ms}
                                    content={message.content}
                                    delivery={message.delivery}
                                    runId={message.run_id}
                                    onOpenFile={openChatFile}
                                    filesDisabled={
                                      running || loadingThread || workflowBusy || editorDirty
                                    }
                                  />
                                  <Verification events={message.run_trace?.events} />
                                  <MessageActions
                                    key={JSON.stringify([
                                      runOptions.workspace_id,
                                      activeId,
                                      message.id,
                                    ])}
                                    role="assistant"
                                    content={message.content}
                                    retryDisabled={
                                      running ||
                                      loadingThread ||
                                      workflowBusy ||
                                      editorDirty ||
                                      !message.run_id ||
                                      !messages.some(
                                        (item) =>
                                          item.role === 'user' && item.run_id === message.run_id,
                                      )
                                    }
                                    onRetry={() => prepareMessageRetry(message, true)}
                                  />
                                </article>
                              ),
                            )}
                            {(running && !terminalReceived) || events.length > 0 || error ? (
                              <article className="assistant-message assistant-message--live">
                                <ConversationRun
                                  scope={{
                                    projectId: runOptions.workspace_id,
                                    threadId: activeId,
                                  }}
                                  events={events}
                                  running={running}
                                  startedAt={liveStartedAt}
                                  onOpenFile={openChatFile}
                                  filesDisabled={
                                    running || loadingThread || workflowBusy || editorDirty
                                  }
                                />
                                {error ? <div className="error-box">{error}</div> : null}
                              </article>
                            ) : null}
                          </div>
                        ) : (
                          <Welcome
                            threads={threads.filter((t) => t.workspace_id === runOptions.workspace_id)}
                            onOpenThread={(id) => void selectThread(id)}
                            projectName={currentProject?.name || runOptions.workspace_id}
                            onSuggestion={run}
                          />
                        )}
                      </div>
                      <ConversationScrollbar containerRef={conversationRef} />
                      {showJumpToBottom ? (
                        <button
                          className="conversation-jump"
                          aria-label="返回底部"
                          title="返回底部"
                          onClick={jumpToBottom}
                        >
                          <ArrowDown size={20} />
                        </button>
                      ) : null}
                    </div>
                  )}
                  <div className="composer-wrap">
                    {running && connection === 'reconnecting' ? (
                      <div className="connection-state" role="status">
                        连接中断，正在重新连接；后台任务继续运行。
                      </div>
                    ) : null}
                    <MessageQueue
                      projectId={runOptions.workspace_id}
                      key={activeId || ''}
                      threadId={activeId}
                      onChanged={() => void refreshThreads()}
                    />
                    {approval ? (
                      <ApprovalCard
                        approval={approval}
                        busy={approvalBusy}
                        permissionMode={permissionMode}
                        onDecide={(approved, scope) => void decideApproval(approved, scope)}
                      />
                    ) : null}
                    {question ? (
                      <UserQuestionCard
                        request={question}
                        busy={questionBusy}
                        onSubmit={(answers) => void submitQuestionAnswer(answers)}
                      />
                    ) : null}
                    {elicitations.length ? (
                      <section className="mcp-elicitations" aria-label="MCP请求">
                        {elicitations.map((request) => (
                          <McpElicitationCard
                            key={request.id}
                            request={request}
                            onResolved={() =>
                              setElicitations((current) =>
                                current.filter((r) => r.id !== request.id),
                              )
                            }
                          />
                        ))}
                      </section>
                    ) : null}
                    {view === 'trace' && error ? <div className="error-box">{error}</div> : null}
                    {!loadingThread ? (
                      <Composer
                        projectless={currentProject?.projectless}
                        onEnsureVoiceThread={ensureVoiceThread}
                        onOpenThread={(id) => void selectThread(id)}
                        key={`composer:${runOptions.workspace_id}:${activeId || ''}`}
                        projectName={currentProject?.name || runOptions.workspace_id}
                        plugins={projectPlugins.plugins}
                        pluginsLoading={projectPlugins.loading}
                        pluginsError={projectPlugins.error}
                        onRefreshPlugins={projectPlugins.refresh}
                        onManagePlugins={() => openManagement('plugins')}
                        reference={reference}
                        running={running}
                        disabled={
                          !projectsLoaded ||
                          permissionSaving ||
                          browserInputBusy ||
                          loadingThread ||
                          workflowBusy ||
                          (!running && editorDirty)
                        }
                        draftScope={{ projectId: runOptions.workspace_id, threadId: activeId }}
                        onSteer={(text, attachments) => addInput(text, 'steer', attachments)}
                        onSubmit={(text, preferences, attachments) =>
                          run(text, preferences, undefined, attachments)
                        }
                        onVoiceTurn={submitVoiceTurn}
                        onCancelVoiceTurn={cancelVoiceTurn}
                        onOpenVoiceScreen={() => {
                          setComputerPanelOpen(true)
                          shellRef.current?.hideBrowser()
                        }}
                        supportsImages={Boolean(selectedSupportsImages)}
                        generalPreferences={generalPreferences}
                        onStop={() => {
                          void stopRun()
                        }}
                        compact={showConversation}
                        predictionSourceRunId={predictionSourceRunId}
                        onModelSettings={() => setModelSettingsOpen(true)}
                        permissionMode={permissionMode}
                        fullAccessApproved={fullAccessApproved}
                        onPermissionChange={changePermission}
                        modelInfo={modelInfo}
                        selectedModel={runOptions.model}
                        onModelChange={(model) => setRunOptions((current) => ({ ...current, model }))}
                        globalVoiceTarget={settingsSection || managementView ? globalVoiceTarget : null}
                        onRevealVoiceControls={() => {
                          leaveSettings()
                          setManagementView(null)
                        }}
                        onConfigureSpeech={() => openSettings('media')}
                        onOpenUtility={openUtility}
                      />
                    ) : (
                      <div className="draft-status">正在读取聊天…</div>
                    )}
                  </div>
                </div>
                {computerPanelOpen && !managementView ? (
                  <ComputerPanel
                    key={`computer:${runOptions.workspace_id}:${activeId}`}
                    threadId={activeId}
                    workspaceId={runOptions.workspace_id}
                    running={running}
                    onClose={() => setComputerPanelOpen(false)}
                    onReference={(text, attachments) => {
                      setReference({ text, attachments, nonce: Date.now() })
                      setView('chat')
                    }}
                  />
                ) : null}
              </div>
            </WorkspaceShell>
          </div>
        </div>
      </section>
      <AppOverlays
        workspaceId={runOptions.workspace_id}
        activeId={activeId}
        activeIdRef={activeIdRef}
        shellRef={shellRef}
        projects={projects}
        threads={threads}
        runOptions={runOptions}
        running={running}
        loadingThread={loadingThread}
        browserInputBusy={browserInputBusy}
        workflowBusy={workflowBusy}
        editorDirty={editorDirty}
        approval={approval}
        question={question}
        elicitations={elicitations}
        currentFileImage={currentFileImage}
        onCloseFileImage={() => setFileImage(undefined)}
        currentVerifiedPreview={currentVerifiedPreview}
        onCloseVerifiedPreview={() => setVerifiedPreview(undefined)}
        utility={utility}
        onSelectUtility={setUtility}
        onCloseUtility={() => setUtility(null)}
        renderUtility={utilityContent}
        searchOpen={searchOpen}
        onCloseSearch={() => setSearchOpen(false)}
        projectDialog={projectDialog}
        onOpenProjectDialog={() => setProjectDialog(true)}
        onCloseProjectDialog={() => setProjectDialog(false)}
        onProjectOpened={(project) => {
          setProjectDialog(false)
          setProjects((current) => [...current.filter((p) => p.id !== project.id), project])
          void refreshProjects()
          newThread(project.id)
        }}
        modelSettingsOpen={modelSettingsOpen}
        onCloseModelSettings={() => setModelSettingsOpen(false)}
        onModelSaved={(model) => {
          setModelInfo(model)
          setRunOptions((current) =>
            !current.model ||
            current.model === model.model ||
            model.variants?.some((variant) => variant.model === current.model)
              ? current
              : { ...current, model: null },
          )
        }}
        messageRetry={messageRetry}
        onCloseMessageRetry={() => setMessageRetry(null)}
        onPreparedRetry={async (threadId, text, attachments) => {
          setMessageRetry(null)
          await selectThread(threadId)
          void refreshThreads()
          if (activeIdRef.current !== threadId) {
            setError(`重发分叉 ${threadId} 已保留；聊天已切换，请回原聊天核对重发。`)
            throw Error('聊天已切换，未自动发送')
          }
          setPendingRetry({ threadId, text, attachments })
        }}
        onSelectThread={selectThread}
        onNewThread={newThread}
        onNewProjectless={() => void newProjectless().catch((err) => setError(String(err)))}
        onVoice={() => void ensureVoiceThread().catch((err) => setError(String(err)))}
        onLeaveSettings={leaveSettings}
        onClearManagement={() => setManagementView(null)}
        onOpenSettingsGeneral={() => openSettings('general-settings')}
        onOpenSearchFile={(projectId, path, line, column) => {
          if (projectId !== runOptions.workspace_id) {
            setArtifactRequest(undefined)
            newThread(projectId)
          }
          leaveSettings()
          setManagementView(null)
          setSearchFileRequest({ projectId, path, line, column, nonce: performance.now() })
        }}
        onShowChat={() => {
          leaveSettings()
          setManagementView(null)
          setView('chat')
        }}
      />
    </main>
  )
}
