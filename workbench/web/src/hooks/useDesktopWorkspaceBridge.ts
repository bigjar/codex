import { useEffect, useRef, type Dispatch, type MutableRefObject, type RefObject, type SetStateAction } from 'react'
import { type ShellHandle } from '../components/WorkspaceShell'
import { attachmentRefs, type AttachmentRef } from '../lib/attachments'
import { openBrowserAddress } from '../lib/browser-launcher'
import { useDesktopCommands } from '../lib/desktop-commands'
import { devApi, devBody } from '../lib/developer'
import { flushDrafts } from '../lib/drafts'
import { fetchThread } from '../lib/stream'
import { chatStorage, formatThread } from '../lib/thread-format'
import type { Thread } from '../types'

export interface ComposerReferenceDraft {
  path?: string
  text?: string
  nonce: number
  attachments?: AttachmentRef[]
  replace?: boolean
}

export interface BrowserOpenRequest {
  threadId: string | null
  nonce: number
  newTabId?: string
}

interface UseDesktopWorkspaceBridgeOptions {
  workspaceId: string
  browserInputBusy: boolean
  running: boolean
  loadingThread: boolean
  workflowBusy: boolean
  activeIdRef: MutableRefObject<string | null>
  controllerRef: MutableRefObject<AbortController | null>
  fileOpenOwnerRef: MutableRefObject<string>
  browserRequestSeqRef: MutableRefObject<number>
  shellRef: RefObject<ShellHandle | null>
  selectThreadRef: MutableRefObject<(id: string) => Promise<void>>
  activate: (id: string | null) => void
  newThread: (projectId?: string) => void
  newProjectless: (detached?: boolean) => Promise<string>
  leaveSettings: () => void
  setManagementView: (view: null) => void
  setNavigationReady: (ready: boolean) => void
  setSidebarCollapsed: Dispatch<SetStateAction<boolean>>
  setProjectDialog: Dispatch<SetStateAction<boolean>>
  setSearchOpen: Dispatch<SetStateAction<boolean>>
  setNewTabBusy: Dispatch<SetStateAction<boolean>>
  setBrowserRequest: Dispatch<SetStateAction<BrowserOpenRequest | undefined>>
  setComputerPanelOpen: Dispatch<SetStateAction<boolean>>
  setReference: Dispatch<SetStateAction<ComposerReferenceDraft | undefined>>
  setThreads: Dispatch<SetStateAction<Thread[]>>
  setError: (message: string) => void
}

export function useDesktopWorkspaceBridge({
  workspaceId,
  browserInputBusy,
  running,
  loadingThread,
  workflowBusy,
  activeIdRef,
  controllerRef,
  fileOpenOwnerRef,
  browserRequestSeqRef,
  shellRef,
  selectThreadRef,
  activate,
  newThread,
  newProjectless,
  leaveSettings,
  setManagementView,
  setNavigationReady,
  setSidebarCollapsed,
  setProjectDialog,
  setSearchOpen,
  setNewTabBusy,
  setBrowserRequest,
  setComputerPanelOpen,
  setReference,
  setThreads,
  setError,
}: UseDesktopWorkspaceBridgeOptions) {
  const newTabNavigation = useRef(false)
  const pendingBrowserThread = useRef<{ owner: string; id: string } | null>(null)

  useEffect(() => {
    chatStorage().setItem('agent-project', workspaceId)
  }, [workspaceId])

  useEffect(() => {
    const open = () => {
      const modal = document.querySelector('dialog[open],.project-overlay')
      if (!modal || modal.classList.contains('command-search')) setSearchOpen(true)
    }
    window.addEventListener('nexus:search-chats', open)
    return () => window.removeEventListener('nexus:search-chats', open)
  }, [setSearchOpen])

  useEffect(() => {
    const query = window.matchMedia('(max-width: 820px)')
    const adapt = () => {
      if (!window.workbenchDesktop && query.matches) setSidebarCollapsed(true)
    }
    query.addEventListener('change', adapt)
    return () => query.removeEventListener('change', adapt)
  }, [setSidebarCollapsed])

  useEffect(
    () =>
      window.workbenchDesktop?.onOpenProject(() => {
        if (!browserInputBusy && !loadingThread) setProjectDialog(true)
      }),
    [browserInputBusy, loadingThread, setProjectDialog],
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
    [selectThreadRef],
  )

  useEffect(() => {
    const open = (event: Event) => {
      const detail = (event as CustomEvent<string | { threadId: string }>).detail
      const id = typeof detail === 'string' ? detail : detail?.threadId
      if (id) void selectThreadRef.current(id)
    }
    window.addEventListener('nexus:voice-open-thread', open)
    return () => window.removeEventListener('nexus:voice-open-thread', open)
  }, [selectThreadRef])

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
      if (detail?.projectId === workspaceId && detail.threadId === activeIdRef.current) {
        setReference({ text: detail.text, attachments: detail.attachments, nonce: Date.now() })
      }
    }
    window.addEventListener('nexus:artifact-annotation', receive)
    return () => window.removeEventListener('nexus:artifact-annotation', receive)
  }, [workspaceId, activeIdRef, setReference])

  const ensureVoiceThread = async () => {
    if (activeIdRef.current) {
      requestAnimationFrame(() => window.dispatchEvent(new Event('nexus:start-voice')))
      return activeIdRef.current
    }
    const id = `thread-${crypto.randomUUID()}`
    const response = await fetch('/api/threads', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ id, workspace_id: workspaceId }),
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
    const projectId = workspaceId
    const owner = fileOpenOwnerRef.current
    const originalThread = activeIdRef.current
    const isCurrent = () =>
      fileOpenOwnerRef.current === owner && activeIdRef.current === originalThread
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
        nonce: ++browserRequestSeqRef.current,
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
        const project = (await fetchThread(id)).thread.workspace_id || workspaceId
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
          if (quick) {
            await window.workbenchDesktop?.openChatWindow?.({ mode: 'quick', threadId: id })
          } else {
            setComputerPanelOpen(true)
          }
          throw err
        } finally {
          if (!quick) await window.workbenchDesktop?.showWindow?.()
        }
      }
    })().catch((err) => setError(String(err)))
  })

  return { ensureVoiceThread, navigateNewTab }
}
