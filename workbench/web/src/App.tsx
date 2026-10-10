import { ChevronRight, RotateCcw } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { OpenProject, ProjectFiles, projectApi, type Project } from './components/ProjectFiles'
import { ModelSettings } from './components/ModelSettings'
import { Integrations, ActivePlugins } from './components/Integrations'
import { Verification } from './components/Verification'
import { RunDetails } from './components/RunDetails'
import { RunHistory } from './components/RunHistory'
import { followRun, cancelRun, resumeRun } from './lib/stream'
import { MarkdownMessage } from './components/MarkdownMessage'
import { RuntimeOptions } from './components/RuntimeOptions'
import { Composer } from './components/Composer'
import { UserMessageContent } from './components/PluginMention'
import { useProjectPlugins } from './lib/integrations'
import { Trajectory } from './components/Trajectory'
import { UserQuestionCard } from './components/RunInteraction'
import { Sidebar } from './components/Sidebar'
import { NavigationRail } from './components/NavigationRail'
import { ScheduledTaskList } from './components/ScheduledTaskList'
import { Welcome } from './components/Welcome'
import { answerUserQuestion, deleteScheduledTask, fetchScheduledTasks, fetchThread, fetchThreads, resolveToolApproval, setScheduledTaskEnabled, streamGraphRun } from './lib/stream'
import type { RunOptions, ApprovalRequest, ConversationMessage, ExecutionMode, ModelInfo, PermissionMode, RunEvent, ScheduledTask, Thread, UserQuestionRequest } from './types'

const isCompactViewport = () => typeof window !== 'undefined' && window.matchMedia('(max-width: 820px)').matches

function formatThread(raw: { id: string; title: string; created_at?: string; updated_at?: string; workspace_id?: string }): Thread {
  const updated = raw.updated_at ? new Date(raw.updated_at) : new Date()
  const now = new Date()
  const today = updated.toDateString() === now.toDateString()
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)
  const isYesterday = updated.toDateString() === yesterday.toDateString()
  const elapsedMinutes = Math.max(0, Math.floor((now.getTime() - updated.getTime()) / 60_000))
  const time = elapsedMinutes < 1 ? '刚刚' : elapsedMinutes < 60 ? `${elapsedMinutes} 分钟` : today ? `${Math.floor(elapsedMinutes / 60)} 小时` : isYesterday ? '昨天' : updated.toLocaleDateString('zh-CN')
  return {
    ...raw,
    group: today ? '今天' : isYesterday ? '昨天' : '更早',
    time,
  }
}

function localMessage(role: ConversationMessage['role'], content: string): ConversationMessage {
  return { id: `local-${role}-${Date.now()}-${Math.random()}`, role, content }
}

const defaultOptions: RunOptions = {workspace_id: "default", isolation: "shared", review: false, acceptance: []}

export default function App() {
  const [managementView, setManagementView] = useState<'skills' | 'plugins' | 'scheduled' | null>(null)
  const [managementProjectId, setManagementProjectId] = useState('default')
  const [runOptions, setRunOptions] = useState<RunOptions>(()=>({...defaultOptions, workspace_id:localStorage.getItem('agent-project') || 'default'}))
  const projectPlugins = useProjectPlugins(runOptions.workspace_id, managementView)
  const [projects, setProjects] = useState<Project[]>([])
  const openManagement = (view: 'skills' | 'plugins' | 'scheduled') => {setManagementProjectId(runOptions.workspace_id); setManagementView(view)}
  const [projectDialog, setProjectDialog] = useState(false)
  const [reference, setReference] = useState<{path:string;nonce:number}>()
  const refreshProjects = async () => {const value=await projectApi('');setProjects(value.projects)}
  useEffect(()=>{void refreshProjects().catch(e=>setError(String(e)))},[])
  useEffect(()=>{localStorage.setItem('agent-project',runOptions.workspace_id)},[runOptions.workspace_id])
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false)
  const [threads, setThreads] = useState<Thread[]>([])
  const [activeId, setActiveId] = useState<string | null>(null)
  const [messages, setMessages] = useState<ConversationMessage[]>([])
  const [inspectOnly, setInspectOnly] = useState(false)
  const [view, setView] = useState<'chat' | 'trace' | 'files'>('chat')
  const [events, setEvents] = useState<RunEvent[]>([])
  const [liveResult, setLiveResult] = useState('')
  const [running, setRunning] = useState(false)
  const [liveStartedAt, setLiveStartedAt] = useState<number|null>(null)
  const [loadingThread, setLoadingThread] = useState(false)
  const [sidebarCollapsed, setSidebarCollapsed] = useState(isCompactViewport)
  useEffect(() => {
    const query = window.matchMedia('(max-width: 820px)')
    const adapt = () => { if (query.matches) setSidebarCollapsed(true) }
    query.addEventListener('change', adapt)
    return () => query.removeEventListener('change', adapt)
  }, [])
  const [error, setError] = useState('')
  const [modelInfo, setModelInfo] = useState<ModelInfo>({ provider: '检测中', model: 'model', configured: false })
  const [approval, setApproval] = useState<ApprovalRequest | null>(null)
  const [approvalBusy, setApprovalBusy] = useState(false)
  const [question, setQuestion] = useState<UserQuestionRequest | null>(null)
  const [questionBusy, setQuestionBusy] = useState(false)
  const [summaryCount, setSummaryCount] = useState(0)
  const [permissionMode, setPermissionMode] = useState<PermissionMode>('workspace-write')
  const [executionMode, setExecutionMode] = useState<ExecutionMode>('ptc')
  const [fullAccessApproved, setFullAccessApproved] = useState(false)
  const [scheduledTasks, setScheduledTasks] = useState<ScheduledTask[]>([])
  const [scheduledTaskBusyId, setScheduledTaskBusyId] = useState<string | null>(null)
  const [scheduledTaskError, setScheduledTaskError] = useState('')
  const runIdRef = useRef<string | null>(null)
  const [modelDraft, setModelDraft] = useState('')
  const controllerRef = useRef<AbortController | null>(null)
  const activeIdRef = useRef<string | null>(null)
  const conversationEndRef = useRef<HTMLDivElement | null>(null)

  const activate = (id: string | null) => {
    if (id) localStorage.setItem("agent-thread", id)
    else localStorage.removeItem("agent-thread")
    activeIdRef.current = id
    setActiveId(id)
  }

  const refreshThreads = useCallback(async (signal?: AbortSignal) => {
    const items = await fetchThreads(signal)
    setThreads(items.map(formatThread))
  }, [])

  const refreshScheduledTasks = useCallback(async (signal?: AbortSignal) => {
    setScheduledTasks(await fetchScheduledTasks(signal))
  }, [])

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

  useEffect(() => {
    const interval = window.setInterval(() => {
      if (document.visibilityState === 'visible') void refreshScheduledTasks().catch(() => undefined)
    }, 15_000)
    return () => window.clearInterval(interval)
  }, [refreshScheduledTasks])

  useEffect(() => {
    conversationEndRef.current?.scrollIntoView({ behavior: running ? 'smooth' : 'auto', block: 'end' })
  }, [messages.length, liveResult, events.length, running])

  const resetRun = () => {
    setInspectOnly(false)
    setLiveStartedAt(null)
    controllerRef.current?.abort()
    setModelDraft('')
    setLiveResult('')
    setEvents([])
    setError('')
    setApproval(null)
    setApprovalBusy(false)
    setQuestion(null)
    setQuestionBusy(false)
  }

  const onEvent = useCallback((event: RunEvent) => {
    if (event.run_id) runIdRef.current = event.run_id
    if (event.kind === "model_delta" && !event.agent_id && (!event.role || event.role === "main")) setModelDraft(current => current + (event.text ?? ""))
    if (event.kind === "agent_round_started" || event.kind === "run_complete") setModelDraft('')
    if (event.kind !== 'run_complete') setEvents((current) => [...current, event])
    if (event.kind === 'model_token' && event.text) setLiveResult((current) => current + event.text)
    if (event.kind === 'run_started') {
      if (event.workspace) setRunOptions(current=>({...current,workspace:event.workspace}))
      if (event.model) setModelInfo(event.model)
      if (event.permission_mode) setPermissionMode(event.permission_mode)
      if (event.execution_mode) setExecutionMode(event.execution_mode)
    }
    if (event.kind === 'memory_summary') setSummaryCount((current) => current + 1)
    if (event.kind === 'run_complete') {
      if (activeIdRef.current === event.thread_id) {
        const message = localMessage('assistant', event.result ?? '')
        message.id = event.message_id ?? message.id
        message.elapsed_ms = event.elapsed_ms
        message.run_trace = event.run_trace
        setMessages((current) => current.some(item => item.id === message.id) ? current : [...current, message])
      }
      setEvents([])
      setLiveResult('')
      if (typeof event.summary_count === 'number') setSummaryCount(event.summary_count)
    }
    if (event.kind === 'user_question_required' && event.question_request_id && event.call_id && event.questions) {
      setQuestion({ id: event.question_request_id, callId: event.call_id, questions: event.questions })
    }
    if (event.kind === 'approval_required' && event.approval_id && event.call_id && event.tool) {
      setApproval({ id: event.approval_id, callId: event.call_id, tool: event.tool, summary: event.summary ?? event.tool, risk: event.risk ?? 'write', diff: event.diff })
    }
    if (event.kind === 'approval_resolved' || event.kind === 'error' || event.kind === 'run_complete') {
      setApproval(null)
      setApprovalBusy(false)
    }
    if (event.kind === 'error' || event.kind === 'run_complete') {
      setQuestion(null)
      setQuestionBusy(false)
    }
    if (event.kind === 'error') setError(event.message ?? '任务执行失败')
  }, [])

  const run = async (value: string) => {
    resetRun()
    let id = activeIdRef.current
    if (!id) {
      id = `thread-${crypto.randomUUID()}`
      const thread = formatThread({ id, title: value.slice(0, 60), workspace_id: runOptions.workspace_id })
      setThreads((current) => [thread, ...current])
      activate(id)
    }
    setMessages((current) => [...current, localMessage('user', value)])
    setRunning(true)
    setLiveStartedAt(Date.now())
    runIdRef.current = null
    const controller = new AbortController()
    controllerRef.current = controller
    try {
      await streamGraphRun(
        value,
        id,
        permissionMode,
        fullAccessApproved,
        executionMode,
        onEvent,
        controller.signal,
        runOptions,
      )
      await Promise.all([refreshThreads(), refreshScheduledTasks()])
      if (activeIdRef.current===id) {const detail=await fetchThread(id);setRunOptions(detail.run_options ?? defaultOptions)}
    } catch (caught) {
      if (!controller.signal.aborted) setError(caught instanceof Error ? caught.message : '任务执行失败')
    } finally {
      if (controllerRef.current === controller) {
        setApproval(null)
        setQuestion(null)
        if (controller.signal.aborted && activeIdRef.current === id) {
          setEvents((current) => [...current, { kind: 'error', message: '执行已停止' }])
          setError('执行已停止')
        }
        setRunning(false)
        controllerRef.current = null
      }
    }
  }

  const connectRun = async (id: string, resume: boolean) => {
    resetRun(); setRunning(true); setLiveStartedAt(Date.now())
    const controller = new AbortController(); controllerRef.current = controller
    try {
      const rid = resume ? await resumeRun(id, runOptions.budget_tokens ?? null) : id
      runIdRef.current = rid
      try {
        const response=await fetch(`/api/runs/${encodeURIComponent(rid)}`,{signal:controller.signal})
        if(response.ok){const saved=await response.json();const start=Date.parse(saved.created_at);if(Number.isFinite(start))setLiveStartedAt(start)}
      } catch { /* Event subscription still works if optional timing metadata is unavailable. */ }
      await followRun(rid, onEvent, controller.signal)
      await refreshThreads()
    } catch (caught) { if (!controller.signal.aborted) setError(String(caught)) }
    finally { if (controllerRef.current === controller) { setRunning(false); controllerRef.current = null } }
  }

  const inspectRun = async (id: string) => {
    resetRun(); setView('trace'); setInspectOnly(true)
    const controller = new AbortController(); controllerRef.current = controller
    try { await followRun(id, event => { if (event.kind !== 'run_complete') setEvents(current => [...current, event]) }, controller.signal) }
    catch (caught) { if (!controller.signal.aborted) setError(String(caught)) }
  }

  const stopRun = async () => {
    try {
      if (!runIdRef.current) throw new Error('运行尚未建立，请稍后重试停止')
      await cancelRun(runIdRef.current)
      controllerRef.current?.abort()
      setRunning(false); setApproval(null); setQuestion(null)
    } catch (caught) { setError(String(caught)) }
  }

  const selectThread = async (id: string) => {
    setManagementView(null)
    if (id === activeIdRef.current || running) return
    resetRun()
    activate(id)
    setMessages([])
    setLoadingThread(true)
    const controller = new AbortController()
    controllerRef.current = controller
    try {
      const detail = await fetchThread(id, controller.signal)
      if (activeIdRef.current === id) {
        setRunOptions(detail.run_options ?? defaultOptions)
        setMessages(detail.messages)
        setSummaryCount(detail.memory.summary_count)
      }
    } catch (caught) {
      if (!controller.signal.aborted) setError(caught instanceof Error ? caught.message : '无法读取对话历史')
    } finally {
      if (activeIdRef.current === id) setLoadingThread(false)
      controllerRef.current = null
    }
  }

  useEffect(() => {
    const last = localStorage.getItem('agent-thread')
    if (last) void selectThread(last)
    return () => controllerRef.current?.abort()
  }, [])

  const newThread = (projectId: string = runOptions.workspace_id) => {
    setManagementView(null)
    if (running) return
    setRunOptions({...defaultOptions, workspace_id: projectId})
    setReference(undefined)
    setView('chat')
    controllerRef.current?.abort()
    setRunning(false)
    setLoadingThread(false)
    setPermissionMode('workspace-write')
    setExecutionMode('ptc')
    setFullAccessApproved(false)
    activate(null)
    setMessages([])
    setSummaryCount(0)
    resetRun()
  }

  const decideApproval = async (approved: boolean, scope: 'once' | 'run' = 'once') => {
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

  const changePermission = (mode: PermissionMode, approved: boolean) => {
    setPermissionMode(mode)
    setFullAccessApproved(mode === 'full-access' && approved)
  }

  const toggleScheduledTask = async (task: ScheduledTask) => {
    if (scheduledTaskBusyId) return
    setScheduledTaskError('')
    setScheduledTaskBusyId(task.id)
    try {
      const updated = await setScheduledTaskEnabled(task.id, !task.enabled)
      setScheduledTasks((current) => current.map((item) => item.id === task.id ? updated : item))
    } catch (caught) {
      setScheduledTaskError(caught instanceof Error ? caught.message : '无法更新定时任务')
    } finally {
      setScheduledTaskBusyId(null)
    }
  }

  const removeScheduledTask = async (task: ScheduledTask) => {
    if (scheduledTaskBusyId || !window.confirm(`删除定时任务“${task.name}”？`)) return
    setScheduledTaskError('')
    setScheduledTaskBusyId(task.id)
    try {
      await deleteScheduledTask(task.id)
      setScheduledTasks((current) => current.filter((item) => item.id !== task.id))
    } catch (caught) {
      setScheduledTaskError(caught instanceof Error ? caught.message : '无法删除定时任务')
    } finally {
      setScheduledTaskBusyId(null)
    }
  }

  const currentProject = projects.find(p=>p.id===runOptions.workspace_id)
  const activeTitle = threads.find((thread) => thread.id === activeId)?.title
  const showConversation = Boolean(activeId || messages.length || running || error)

  return (
    <main className="app-shell">
      <NavigationRail active={managementView || 'projects'} onManagement={openManagement} onProjects={() => {
        setManagementView(null)
        if (isCompactViewport()) setSidebarCollapsed(managementView ? false : !sidebarCollapsed)
      }}/>
      <div style={{display: managementView ? 'none' : 'contents'}}>
      <Sidebar
        projects={projects} projectId={runOptions.workspace_id} busy={running || loadingThread}
        onProject={id=>newThread(id)} onOpenProject={()=>setProjectDialog(true)}
        onCloseProject={id=>{void projectApi('/'+id,{method:'DELETE'}).then(async()=>{await refreshProjects();if(id===runOptions.workspace_id)newThread(projects.find(p=>p.id!==id&&!p.closed)?.id || 'default')}).catch(e=>setError(String(e)))}}
        onProjectsChanged={async()=>{await Promise.all([refreshProjects(),refreshThreads()])}}
        onArchived={id=>{if(id===runOptions.workspace_id)newThread(id)}}
        onThreadArchived={id=>{if(id===activeId)newThread()}}
        threads={threads}
        activeId={activeId}
        onSelect={(id) => { void selectThread(id) }}
        onNew={()=>newThread()}
        collapsed={sidebarCollapsed}
        onCollapse={() => setSidebarCollapsed((value) => !value)}
      />
      </div>
      <section className="workspace">
        <header className="workspace-header">
          <div>
            {managementView ? <strong>{managementView === 'scheduled' ? '定时任务' : managementView === 'skills' ? '技能' : '插件'}</strong> : activeId ? <><span>{currentProject?.name || runOptions.workspace_id}</span><ChevronRight size={13} /><strong>{activeTitle ?? '对话'}</strong></> : <strong>新任务</strong>}
          </div>
          <div>
            {managementView ? <button className="integration-button" onClick={() => setManagementView(null)}>返回对话</button> : null}
            <span className={`model-status ${modelInfo.configured ? 'model-status--ready' : ''}`}>
              <i />{modelInfo.configured ? `${modelInfo.provider} · ${modelInfo.model}${summaryCount ? ` · 已摘要 ${summaryCount} 次` : ''}` : '模型未配置'}
            </span>
            {activeId ? <button className="icon-button" onClick={()=>newThread()} disabled={running} aria-label="新建任务"><RotateCcw size={16} /></button> : null}
          </div>
        </header>

        {managementView && managementView !== 'scheduled' ? <Integrations key={managementView + managementProjectId} page={managementView} projectLocked={loadingThread} projectId={managementProjectId} projects={projects} onPage={setManagementView} /> : null}
        {managementView === 'scheduled' ? <ScheduledTaskList tasks={scheduledTasks} busyId={scheduledTaskBusyId} error={scheduledTaskError} onToggle={task => {void toggleScheduledTask(task)}} onDelete={task => {void removeScheduledTask(task)}} onConversation={() => setManagementView(null)}/> : null}
        <div style={{display: managementView ? 'none' : 'contents'}}>
        <div className="project-location"><strong>{currentProject?.name || runOptions.workspace_id}</strong><span>{runOptions.workspace || currentProject?.path || '项目目录不可用'}</span>{runOptions.isolation==='worktree'?<small title={currentProject?.path}>独立工作目录{!runOptions.workspace?' · 启动后创建':''}</small>:null}<button disabled={running || loadingThread} onClick={()=>setProjectDialog(true)}>打开项目</button></div>
        <nav className="workspace-tabs" aria-label="会话视图">
          <button className={view === 'chat' ? 'selected' : ''} onClick={() => setView('chat')}>对话</button>
          <button className={view === 'trace' ? 'selected' : ''} onClick={() => setView('trace')}>轨迹</button>
          <button className={view==='files'?'selected':''} onClick={()=>setView('files')}>文件</button>
        </nav>
        <RunHistory threadId={activeId} running={running} onFollow={(id, resume) => { void connectRun(id, resume) }} onInspect={id => { void inspectRun(id) }} />
        <div className="workspace-body">
          {view === 'files' ? (currentProject ? <ProjectFiles key={currentProject.id + activeId} project={currentProject} threadId={activeId} disabled={running} onReference={path=>{setReference({path,nonce:Date.now()});setView('chat')}} /> : <p>请先打开项目文件夹。</p>) : view === 'trace' ? <Trajectory key={activeId} messages={inspectOnly ? [] : messages} events={events} running={running} /> : (

          <div className="conversation">
            {showConversation ? (
              <div className="conversation-content">
                {loadingThread ? <div className="history-loading">正在恢复 SQLite 对话记录…</div> : null}
                {messages.map((message) => message.role === 'user' ? (
                  <article className="user-message" key={message.id}><span>你</span><p><UserMessageContent content={message.content}/></p></article>
                ) : (
                  <article className="assistant-message assistant-message--history" key={message.id}>
                      <RunDetails elapsedMs={message.elapsed_ms} trace={message.run_trace} />
                      <MarkdownMessage content={message.content} />
                      <Verification events={message.run_trace?.events} />
                    </article>

                ))}
                {running || liveResult || error ? (
                  <article className="assistant-message assistant-message--live">
                    <RunDetails events={events} running={running} startedAt={liveStartedAt} />


                    {liveResult || modelDraft ? <MarkdownMessage content={liveResult || modelDraft} /> : null}
                    {error ? <div className="error-box">{error}</div> : null}
                  </article>
                ) : null}
                <div ref={conversationEndRef} />
              </div>
            ) : <Welcome projectName={currentProject?.name || runOptions.workspace_id} onSuggestion={run} />}
          </div>
          )}
          <div className="composer-wrap">
            {approval ? <div className="approval-card"><strong>等待批准 · {approval.tool}</strong><p>{approval.summary}</p>{approval.diff ? <pre className="approval-diff">{approval.diff}</pre> : null}<div className="approval-actions"><button disabled={approvalBusy} onClick={() => void decideApproval(false)}>拒绝</button><button className="approve-button" disabled={approvalBusy} onClick={() => void decideApproval(true)}>批准一次</button>{permissionMode !== 'full-access' ? <button disabled={approvalBusy} onClick={() => void decideApproval(true, 'run')}>本次运行允许同类修改／相同命令</button> : null}</div></div> : null}
            {question ? <UserQuestionCard request={question} busy={questionBusy} onSubmit={(answers) => void submitQuestionAnswer(answers)} /> : null}
            {view === 'trace' && error ? <div className="error-box">{error}</div> : null}
            <RuntimeOptions key={`settings:${projects.map(p=>p.id).join()}`} value={runOptions} onChange={setRunOptions} running={running} bound={messages.length > 0} />
            <ActivePlugins plugins={projectPlugins.plugins} onManage={() => openManagement('plugins')} />
            <Composer key={`composer:${runOptions.workspace_id}`}
              projectName={currentProject?.name || runOptions.workspace_id}
              plugins={projectPlugins.plugins}
              pluginsLoading={projectPlugins.loading}
              pluginsError={projectPlugins.error}
              onRefreshPlugins={projectPlugins.refresh}
              onManagePlugins={() => openManagement('plugins')}
              reference={reference}
              running={running}
              onSubmit={run}
              onStop={() => { void stopRun() }}
              compact={showConversation}
              modelName={modelInfo.model}
              onModelSettings={() => setModelSettingsOpen(true)}
              permissionMode={permissionMode}
              fullAccessApproved={fullAccessApproved}
              onPermissionChange={changePermission}
              executionMode={executionMode}
              onExecutionModeChange={setExecutionMode}
            />
          </div>
        </div>
        </div>
      </section>
      {projectDialog ? <OpenProject onClose={()=>setProjectDialog(false)} onOpen={project=>{setProjectDialog(false);void refreshProjects();newThread(project.id)}} /> : null}
      {modelSettingsOpen ? <ModelSettings running={running} onClose={() => setModelSettingsOpen(false)} onSaved={setModelInfo} /> : null}
    </main>
  )
}
