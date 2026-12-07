import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from 'react'
import { memoryApi, type ChatMemoryPreferences } from '../lib/local-memory'
import { sendInput } from '../components/MessageQueue'
import type { ShellHandle } from '../components/WorkspaceShell'
import type { AttachmentRef } from '../lib/attachments'
import type { PermissionPreset } from '../lib/project-permissions'
import {
  answerUserQuestion,
  cancelRun,
  fetchThread,
  followRun,
  resolveToolApproval,
  resumeRun,
  streamGraphRun,
} from '../lib/stream'
import { formatThread, localMessage } from '../lib/thread-format'
import type { VoiceScope, VoiceTurn } from '../lib/voice-session'
import { submitScopedVoiceTurn } from '../lib/voice-submit'
import type {
  ApprovalRequest,
  ConversationMessage,
  ElicitationRequest,
  ExecutionMode,
  ModelInfo,
  PermissionMode,
  RunEvent,
  RunOptions,
  Thread,
  UserQuestionRequest,
} from '../types'

interface UseRunStreamOptions {
  activeIdRef: MutableRefObject<string | null>
  shellRef: MutableRefObject<ShellHandle | null>
  autoPreviewRef: MutableRefObject<boolean>
  browserAutoOpenRef: MutableRefObject<boolean>
  browserRequestSeq: MutableRefObject<number>
  onOptimisticUserMessage: () => void
  permissionSaveRef: MutableRefObject<boolean>
  permissionContextRef: MutableRefObject<{ projectId: string; approved: boolean }>
  projectsLoaded: boolean
  editorDirty: boolean
  permissionMode: PermissionMode
  fullAccessApproved: boolean
  executionMode: ExecutionMode
  runOptions: RunOptions
  setRunOptions: Dispatch<SetStateAction<RunOptions>>
  setModelInfo: Dispatch<SetStateAction<ModelInfo>>
  setExecutionMode: Dispatch<SetStateAction<ExecutionMode>>
  setPermissionSelection: Dispatch<
    SetStateAction<(PermissionPreset & { projectId: string }) | null>
  >
  setMessages: Dispatch<SetStateAction<ConversationMessage[]>>
  setThreads: Dispatch<SetStateAction<Thread[]>>
  setSummaryCount: Dispatch<SetStateAction<number>>
  setError: Dispatch<SetStateAction<string>>
  setView: Dispatch<SetStateAction<'chat' | 'trace'>>
  setComputerPanelOpen: Dispatch<SetStateAction<boolean>>
  setArtifactRequest: Dispatch<
    SetStateAction<
      { path: string; line?: number; column?: number; nonce: number } | undefined
    >
  >
  setBrowserRequest: Dispatch<
    SetStateAction<
      { threadId: string | null; nonce: number; newTabId?: string } | undefined
    >
  >
  activate: (id: string | null) => void
  refreshThreads: (signal?: AbortSignal) => Promise<void>
  refreshScheduledTasks: () => Promise<void>
}

export function useRunStream({
  activeIdRef,
  shellRef,
  autoPreviewRef,
  browserAutoOpenRef,
  browserRequestSeq,
  onOptimisticUserMessage,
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
}: UseRunStreamOptions) {
  const [events, setEvents] = useState<RunEvent[]>([])
  const [running, setRunning] = useState(false)
  const [inspectOnly, setInspectOnly] = useState(false)
  const [connection, setConnection] = useState<'connected' | 'reconnecting'>('connected')
  const [terminalReceived, setTerminalReceived] = useState(false)
  const [liveStartedAt, setLiveStartedAt] = useState<number | null>(null)
  const [approval, setApproval] = useState<ApprovalRequest | null>(null)
  const [approvalBusy, setApprovalBusy] = useState(false)
  const [question, setQuestion] = useState<UserQuestionRequest | null>(null)
  const [questionBusy, setQuestionBusy] = useState(false)
  const [elicitations, setElicitations] = useState<ElicitationRequest[]>([])

  const runIdRef = useRef<string | null>(null)
  const controllerRef = useRef<AbortController | null>(null)
  const eventBufferRef = useRef<RunEvent[]>([])
  const eventFrameRef = useRef<number | null>(null)
  const eventSeqRef = useRef(new Set<string>())
  const voicePosting = useRef(false)
  const voiceAccepted = useRef<(runId: string, threadId: string) => void>(() => {})

  useEffect(
    () => () => {
      if (eventFrameRef.current !== null) cancelAnimationFrame(eventFrameRef.current)
    },
    [],
  )

  const resetRun = useCallback(() => {
    setElicitations([])
    browserAutoOpenRef.current = true
    setTerminalReceived(false)
    setInspectOnly(false)
    setLiveStartedAt(null)
    setConnection('connected')
    runIdRef.current = null
    controllerRef.current?.abort()
    controllerRef.current = null
    if (eventFrameRef.current !== null) cancelAnimationFrame(eventFrameRef.current)
    eventFrameRef.current = null
    eventBufferRef.current = []
    eventSeqRef.current.clear()
    setEvents([])
    setError('')
    setApproval(null)
    setApprovalBusy(false)
    setQuestion(null)
    setQuestionBusy(false)
  }, [browserAutoOpenRef, setError])

  const onEvent = useCallback(
    (event: RunEvent) => {
      if (
        event.kind === 'artifact_generated' &&
        event.file &&
        event.thread_id === activeIdRef.current &&
        autoPreviewRef.current
      ) {
        setArtifactRequest({ path: event.file, nonce: Date.now() })
        shellRef.current?.open('editor')
      }
      if (event.kind === 'mcp_app_created') shellRef.current?.open('apps')
      if (
        event.kind === 'mcp_elicitation_required' &&
        event.elicitation_id &&
        event.run_id &&
        event.thread_id &&
        event.connector &&
        event.mode
      ) {
        const request: ElicitationRequest = {
          id: event.elicitation_id,
          runId: event.run_id,
          threadId: event.thread_id,
          connector: event.connector,
          mode: event.mode,
          message: event.message || '',
          schema: event.schema,
          url: event.url,
          revision: event.revision ?? 0,
          draft: event.draft || {},
          expiresAt: event.expires_at || '',
        }
        setElicitations((current) => {
          const prior = current.find((r) => r.id === request.id)
          return prior && prior.revision > request.revision
            ? current
            : [...current.filter((r) => r.id !== request.id), request]
        })
      }
      if (event.kind === 'mcp_elicitation_resolved' && event.elicitation_id) {
        setElicitations((current) => current.filter((r) => r.id !== event.elicitation_id))
      }
      if (event.kind === 'run_complete' || event.kind === 'error') setElicitations([])
      if (event.seq !== undefined) {
        const key = `${event.run_id ?? ''}:${event.source_run_id ?? ''}:${event.seq}`
        if (eventSeqRef.current.has(key)) return
        eventSeqRef.current.add(key)
      }
      if (event.run_id) runIdRef.current = event.run_id
      if (event.kind === 'tool_call' && event.tool?.startsWith('computer_')) {
        setComputerPanelOpen(true)
        shellRef.current?.hideBrowser()
      }
      if (
        event.kind === 'tool_call' &&
        event.tool?.startsWith('browser_') &&
        browserAutoOpenRef.current
      ) {
        setBrowserRequest({ threadId: activeIdRef.current, nonce: ++browserRequestSeq.current })
      }
      if (event.kind !== 'run_complete' && !event.recovery) {
        eventBufferRef.current.push(event)
        if (eventFrameRef.current === null) {
          eventFrameRef.current = requestAnimationFrame(() => {
            eventFrameRef.current = null
            setEvents([...eventBufferRef.current])
          })
        }
      }
      if (event.kind === 'run_started') {
        if (event.workspace) setRunOptions((current) => ({ ...current, workspace: event.workspace }))
        if (event.model) setModelInfo(event.model)
        if (event.permission_mode) {
          setPermissionSelection({
            projectId: permissionContextRef.current.projectId,
            permission_mode: event.permission_mode,
            full_access_approved:
              event.permission_mode === 'full-access' && permissionContextRef.current.approved,
          })
        }
        if (event.execution_mode) setExecutionMode(event.execution_mode)
      }
      if (event.kind === 'memory_summary') setSummaryCount((current) => current + 1)
      if (event.kind === 'run_complete') {
        if (eventFrameRef.current !== null) cancelAnimationFrame(eventFrameRef.current)
        eventFrameRef.current = null
        if (activeIdRef.current === event.thread_id) {
          const message = localMessage('assistant', event.result ?? '')
          message.id = event.message_id ?? message.id
          message.run_id = event.run_id
          message.delivery = event.delivery
          message.elapsed_ms =
            event.elapsed_ms ??
            Math.max(0, ...eventBufferRef.current.map((item) => item.at_ms ?? 0))
          message.run_trace = event.run_trace ?? {
            events: [...eventBufferRef.current],
            notes: [],
            tools: [],
            outputs: [],
          }
          setMessages((current) =>
            current.some((item) => item.id === message.id) ? current : [...current, message],
          )
        }
        eventBufferRef.current = []
        setEvents([])
        setTerminalReceived(true)
        setRunning(false)
        void refreshThreads().catch(() => {})
        setError('')
        if (typeof event.summary_count === 'number') setSummaryCount(event.summary_count)
      }
      if (
        event.kind === 'user_question_required' &&
        event.question_request_id &&
        event.call_id &&
        event.questions
      ) {
        setQuestion({
          id: event.question_request_id,
          callId: event.call_id,
          questions: event.questions,
        })
      }
      if (event.kind === 'approval_required' && event.approval_id && event.call_id && event.tool) {
        setApprovalBusy(false)
        setApproval({
          id: event.approval_id,
          callId: event.call_id,
          tool: event.tool,
          summary: event.summary ?? event.tool,
          risk: event.risk ?? 'write',
          diff: event.diff,
          permissionRequest: event.permission_request,
          paths: event.permission_paths,
          network: event.network,
        })
      }
      if (event.kind === 'tool_result' && event.call_id) {
        setApproval((current) => (current?.callId === event.call_id ? null : current))
      }
      if (
        event.kind === 'plugin_hook_async' &&
        !['scheduled', 'running'].includes(event.status ?? '')
      ) {
        setApproval((current) => (current?.callId === event.receipt?.call_id ? null : current))
      }
      if (
        event.kind === 'approval_resolved' ||
        event.kind === 'error' ||
        event.kind === 'run_complete'
      ) {
        setApproval(null)
        setApprovalBusy(false)
      }
      if (event.kind === 'error' || event.kind === 'run_complete') {
        setQuestion(null)
        setQuestionBusy(false)
      }
      if (event.kind === 'error') setError(event.message ?? '任务执行失败')
    },
    [
      activeIdRef,
      autoPreviewRef,
      browserAutoOpenRef,
      browserRequestSeq,
      permissionContextRef,
      refreshThreads,
      setArtifactRequest,
      setBrowserRequest,
      setComputerPanelOpen,
      setError,
      setExecutionMode,
      setMessages,
      setModelInfo,
      setPermissionSelection,
      setRunOptions,
      setSummaryCount,
      shellRef,
    ],
  )

  const connectRun = async (id: string, resume: boolean) => {
    resetRun()
    setRunning(true)
    setLiveStartedAt(Date.now())
    const controller = new AbortController()
    controllerRef.current = controller
    try {
      const rid = resume ? await resumeRun(id, runOptions.budget_tokens ?? null) : id
      runIdRef.current = rid
      try {
        const response = await fetch(`/api/runs/${encodeURIComponent(rid)}`, {
          signal: controller.signal,
        })
        if (response.ok) {
          const saved = await response.json()
          const start = Date.parse(saved.created_at)
          if (Number.isFinite(start)) setLiveStartedAt(start)
        }
      } catch {
        /* Event subscription still works if optional timing metadata is unavailable. */
      }
      const detail = await fetchThread(activeIdRef.current || '', controller.signal).catch(
        () => null,
      )
      if (detail && controllerRef.current === controller) setMessages(detail.messages)
      await followRun(
        rid,
        (event) => {
          if (controllerRef.current === controller && !controller.signal.aborted) onEvent(event)
        },
        controller.signal,
        -1,
        (state) => {
          if (controllerRef.current === controller) setConnection(state)
        },
      )
      await refreshThreads()
    } catch (caught) {
      if (!controller.signal.aborted) setError(String(caught))
    } finally {
      if (controllerRef.current === controller) {
        setRunning(false)
        controllerRef.current = null
      }
    }
  }

  const cancelVoiceTurn = async (scope: VoiceScope, id: string) => {
    const response = await fetch(`/api/runs/${encodeURIComponent(id)}`, { cache: 'no-store' })
    if (!response.ok) throw Error('无法核对语音运行绑定')
    const bound = await response.json()
    if (bound.thread_id !== scope.threadId || bound.request.workspace_id !== scope.projectId) {
      throw Error('语音运行不属于绑定聊天，拒绝取消')
    }
    if (['running', 'waiting'].includes(bound.status)) await cancelRun(id)
    if (activeIdRef.current === scope.threadId && runIdRef.current === id) {
      controllerRef.current?.abort()
      setRunning(false)
      setApproval(null)
      setQuestion(null)
    }
  }

  const addInput = async (
    value: string,
    mode: 'queue' | 'steer',
    attachments: AttachmentRef[] = [],
  ): Promise<boolean> => {
    const id = activeIdRef.current
    const rid = runIdRef.current
    if (!id || !rid) {
      setError('运行尚未建立，请稍后重试')
      return false
    }
    try {
      const item = await sendInput(id, rid, value, mode, attachments)
      if (item.status === 'rejected' || item.status === 'unknown') {
        if (activeIdRef.current === id) setError(item.error || '补充要求未确认，未自动重发')
        return false
      }
      return true
    } catch (caught) {
      if (activeIdRef.current === id) setError(String(caught))
      return false
    }
  }

  const run = async (
    value: string,
    memoryPreferences?: ChatMemoryPreferences,
    operation?: 'compact',
    attachments: AttachmentRef[] = [],
    voice?: { request: VoiceTurn; accepted: (id: string) => void },
  ): Promise<boolean> => {
    if (
      voice &&
      (voice.request.signal.aborted ||
        voice.request.threadId !== activeIdRef.current ||
        voice.request.projectId !== runOptions.workspace_id ||
        running ||
        controllerRef.current)
    ) {
      return false
    }
    if (!projectsLoaded || permissionSaveRef.current) {
      setError('项目权限正在读取或保存，请稍后发送。')
      return false
    }
    if (running) return addInput(value, 'queue', attachments)
    if (editorDirty) {
      setError('请先保存或关闭未保存文件，再启动任务。')
      return false
    }
    resetRun()
    let id = activeIdRef.current
    const newThreadFlag = !id
    if (!id) {
      id = `thread-${crypto.randomUUID()}`
      if (memoryPreferences && Object.keys(memoryPreferences).length) {
        try {
          await memoryApi(`/threads/${encodeURIComponent(id)}/local-memory`, {
            method: 'PUT',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify(memoryPreferences),
          })
        } catch (caught) {
          setError(String(caught))
          return false
        }
      }
    }
    const optimistic = { ...localMessage('user', value), attachments }
    setMessages((current) => [...current, optimistic])
    onOptimisticUserMessage()
    setRunning(true)
    setLiveStartedAt(Date.now())
    runIdRef.current = null
    const controller = new AbortController()
    controllerRef.current = controller
    const selectedId = id
    return new Promise<boolean>((resolve) => {
      let accepted = false
      let acceptedId = ''
      let voiceAborted = voice?.request.signal.aborted === true
      const abortVoice = () => {
        voiceAborted = true
        if (acceptedId && voice) {
          void cancelVoiceTurn(
            { projectId: voice.request.projectId, threadId: voice.request.threadId, root: '' },
            acceptedId,
          )
            .catch((err) => setError(`语音停止回执未知：${err}`))
            .finally(() => controller.abort())
        }
      }
      voice?.request.signal.addEventListener('abort', abortVoice, { once: true })
      const receive = (event: RunEvent) => {
        if (
          controllerRef.current === controller &&
          activeIdRef.current === selectedId &&
          !controller.signal.aborted
        ) {
          onEvent(event)
        }
      }
      void (async () => {
        try {
          await streamGraphRun(
            value,
            selectedId,
            permissionMode,
            fullAccessApproved,
            executionMode,
            receive,
            controller.signal,
            runOptions,
            (state) => {
              if (controllerRef.current === controller) setConnection(state)
            },
            (rid) => {
              accepted = true
              acceptedId = rid
              if (controllerRef.current === controller) {
                runIdRef.current = rid
                setMessages((current) =>
                  current.map((message) =>
                    message.id === optimistic.id ? { ...message, run_id: rid } : message,
                  ),
                )
                if (newThreadFlag) {
                  setThreads((current) => [
                    formatThread({
                      id: selectedId,
                      title: value.slice(0, 60) || '附件',
                      workspace_id: runOptions.workspace_id,
                    }),
                    ...current.filter((t) => t.id !== selectedId),
                  ])
                  activate(selectedId)
                }
              }
              voice?.accepted(rid)
              if (voiceAborted && voice) {
                void cancelVoiceTurn(
                  { projectId: voice.request.projectId, threadId: voice.request.threadId, root: '' },
                  rid,
                )
                  .catch((err) => setError(`语音停止回执未知：${err}`))
                  .finally(() => controller.abort())
              }
              resolve(true)
            },
            operation,
            attachments,
            voice ? { clientRequestId: voice.request.clientRequestId, singlePost: true } : undefined,
          )
          await Promise.all([refreshThreads(), refreshScheduledTasks()])
        } catch (err) {
          if (!controller.signal.aborted && controllerRef.current === controller) {
            setError(String(err))
          }
        } finally {
          voice?.request.signal.removeEventListener('abort', abortVoice)
          if (!accepted) {
            setMessages((current) => current.filter((m) => m.id !== optimistic.id))
            resolve(false)
          }
          if (controllerRef.current === controller) {
            setRunning(false)
            controllerRef.current = null
          }
        }
      })()
    })
  }

  const submitVoiceTurn = async (request: VoiceTurn): Promise<{ runId: string }> => {
    if (
      !projectsLoaded ||
      permissionSaveRef.current ||
      request.signal.aborted ||
      voicePosting.current ||
      (permissionMode === 'full-access' && !fullAccessApproved)
    ) {
      throw Object.assign(Error('语音已停止或提交尚未确认'), { unsent: true })
    }
    voicePosting.current = true
    try {
      const result = await submitScopedVoiceTurn(request, permissionMode, executionMode)
      voiceAccepted.current(result.runId, request.threadId)
      return result
    } finally {
      voicePosting.current = false
    }
  }

  const inspectRun = async (id: string) => {
    resetRun()
    setView('trace')
    setInspectOnly(true)
    const controller = new AbortController()
    controllerRef.current = controller
    try {
      await followRun(
        id,
        (event) => {
          if (event.kind !== 'run_complete') setEvents((current) => [...current, event])
        },
        controller.signal,
      )
    } catch (caught) {
      if (!controller.signal.aborted) setError(String(caught))
    }
  }

  voiceAccepted.current = (runId, threadId) => {
    void refreshThreads()
    if (activeIdRef.current === threadId) void connectRun(runId, false)
  }

  const stopRun = async () => {
    try {
      if (!runIdRef.current) throw new Error('运行尚未建立，请稍后重试停止')
      await cancelRun(runIdRef.current)
      controllerRef.current?.abort()
      setRunning(false)
      setApproval(null)
      setQuestion(null)
    } catch (caught) {
      setError(String(caught))
    }
  }

  const decideApproval = async (
    approved: boolean,
    scope: 'once' | 'run' | 'turn' | 'session' = 'once',
  ) => {
    if (!approval || approvalBusy) return
    setApprovalBusy(true)
    try {
      await resolveToolApproval(approval.id, approved, scope)
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : '审批请求处理失败')
      setApprovalBusy(false)
    }
  }

  const submitQuestionAnswer = async (answers: Record<string, string>) => {
    if (!question || questionBusy) return
    setQuestionBusy(true)
    try {
      await answerUserQuestion(question.id, answers)
      setQuestion(null)
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : '提交回答失败')
    } finally {
      setQuestionBusy(false)
    }
  }

  return {
    events,
    setEvents,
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
  }
}
