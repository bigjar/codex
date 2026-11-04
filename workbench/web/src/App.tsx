import {projectPermission,defaultPermission,projectPermissionChangedKey,type PermissionPreset} from './lib/project-permissions'
import {ChatContext} from './components/ChatContext'
import {McpAppsPanel} from './components/McpApps'
import { ArrowDown, ChevronDown, Ellipsis, Folder, Globe, History, Monitor, PanelLeftClose, PanelLeftOpen, SquarePlus, Settings2, Sparkles, TerminalSquare, Workflow } from 'lucide-react'
import {AttachmentList} from './components/Attachments'
import {MessageRetry} from './components/MessageRetry'
import {MessageActions} from './components/MessageActions'
import type {AttachmentRef} from './lib/attachments'
import type {VoiceTurn,VoiceScope} from './lib/voice-session'
import {submitScopedVoiceTurn} from './lib/voice-submit'
import { flushDrafts } from './lib/drafts'
import { MessageQueue,sendInput } from './components/MessageQueue'
import { BrowserPanel } from './components/BrowserPanel'
import { ComputerPanel } from './components/ComputerPanel'
import { FileEditor } from './components/FileEditor'
import { GitReview } from './components/GitReview'
import { WorkspaceShell, type ShellHandle } from './components/WorkspaceShell'
import { useCallback, useEffect, useRef, useState } from 'react'
import { OpenProject, ProjectDirectories, projectApi, type Project } from './components/ProjectFiles'
import {LocalEnvironmentEditor} from './components/LocalEnvironment'
import {WorkspaceUtilities,utilityLabels,type WorkspaceUtility} from './components/WorkspaceUtilities'
import {ActionMenu,DialogSurface} from './components/InteractionSurface'
import {markThreadOpened,consumeProjectPermissionReset,projectPermissionResetPrefix} from './components/ThreadActions'
import type {FileReference} from './lib/file-reference'
import {MediaPanel} from './components/MediaPanel'
import {useAppearance,LocalCompanion} from './components/AppearanceSettings'
import { ModelSettings } from './components/ModelSettings'
import { Integrations } from './components/Integrations'
import { Verification } from './components/Verification'
import { RunHistory } from './components/RunHistory'
import { followRun, cancelRun, resumeRun } from './lib/stream'
import { ConversationRun } from './components/ConversationRun'
import { ConversationScrollbar } from './components/ConversationScrollbar'
import {isTimelineAnchorLocked,releaseTimelineAnchor,TIMELINE_ANCHOR_RELEASED} from './lib/timeline-anchor'
import { RuntimeOptions } from './components/RuntimeOptions'
import { ThreadPermissions } from './components/ThreadPermissions'
import { SessionWorkflows } from './components/SessionWorkflows'
import {RemoteHandoff} from './components/RemoteHandoff'
import { Composer } from './components/Composer'
import { UserMessageContent } from './components/PluginMention'
import { useProjectPlugins } from './lib/integrations'
import { Trajectory } from './components/Trajectory'
import { UserQuestionCard } from './components/RunInteraction'
import {McpElicitationCard} from './components/McpElicitation'
import type {ElicitationRequest} from './types'
import { Sidebar } from './components/Sidebar'
import { SettingsPage, SettingsSidebar, settingsRoute, settingsLocation, type SettingsSection } from './components/SettingsPage'
import { memoryApi, type ChatMemoryPreferences } from './lib/local-memory'
import { useGeneralPreferences } from './lib/general-preferences'
import {attachmentRefs} from './lib/attachments'
import {devApi,devBody} from './lib/developer'
import {useDesktopCommands} from './lib/desktop-commands'
import {ChatWindowControls} from './components/KeyboardShortcutsSettings'
import './settings.css'
import { NavigationRail } from './components/NavigationRail'
import { ScheduledTaskList } from './components/ScheduledTaskList'
import { Welcome } from './components/Welcome'
import { answerUserQuestion, saveScheduledTask, cancelScheduledTask, scheduleNotices, readScheduleNotice, deleteScheduledTask, fetchScheduledTasks, fetchThread, fetchThreads, resolveToolApproval, setScheduledTaskEnabled, streamGraphRun } from './lib/stream'
import type { RunOptions, ApprovalRequest, ConversationMessage, ExecutionMode, ModelInfo, PermissionMode, RunEvent, ScheduledTask, ScheduleNotice, Thread, UserQuestionRequest } from './types'

const isCompactViewport = () => typeof window !== 'undefined' && !window.workbenchDesktop && window.matchMedia('(max-width: 820px)').matches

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

const chatStorage=()=>new URLSearchParams(window.location.search).has('window')?sessionStorage:localStorage
const defaultOptions: RunOptions = {workspace_id: "default", isolation: "shared", review: false, acceptance: []}

export default function App() {
  useAppearance()
  const [settingsSection,setSettingsSection]=useState<SettingsSection|null>(settingsRoute)
  const [settingsVisited,setSettingsVisited]=useState(()=>settingsRoute()!==null)
  const lastSettingsSection=useRef<SettingsSection>(settingsSection||'general-settings')
  if(settingsSection)lastSettingsSection.current=settingsSection
  const {preferences:generalPreferences}=useGeneralPreferences()
  const openSettings=(section:SettingsSection='general-settings')=>{setUtility(null);setSettingsVisited(true);setSettingsSection(section);window.history.pushState(null,'',settingsLocation(section))}
  const leaveSettings=()=>{setSettingsSection(null);if(window.location.pathname.startsWith('/settings'))window.history.pushState(null,'','/')}
  useEffect(()=>{const pop=()=>setSettingsSection(settingsRoute());window.addEventListener('popstate',pop);return()=>window.removeEventListener('popstate',pop)},[])
  const [managementView, setManagementView] = useState<'skills' | 'plugins' | 'scheduled' | null>(null)
  const [managementProjectId, setManagementProjectId] = useState('default')
  const [utility,setUtility]=useState<WorkspaceUtility|null>(null)
  const [contentPanelOpen,setContentPanelOpen]=useState(false)
  const [runOptions, setRunOptions] = useState<RunOptions>(()=>({...defaultOptions, workspace_id:chatStorage().getItem('agent-project') || 'default'}))
  const projectPlugins = useProjectPlugins(runOptions.workspace_id, managementView)
  const [projects, setProjects] = useState<Project[]>([])
  const [projectsLoaded,setProjectsLoaded]=useState(false)
  const projectPermissionWrites=useRef(new Map<string,PermissionPreset>())
  const projectRefreshSequence=useRef(0)
  const openManagement = (view: 'skills' | 'plugins' | 'scheduled') => {leaveSettings();setManagementProjectId(runOptions.workspace_id); setManagementView(view)}
  const [projectDialog, setProjectDialog] = useState(false)
  const [reference, setReference] = useState<{path?:string;text?:string;nonce:number;attachments?:AttachmentRef[];replace?:boolean}>()
  const [artifactRequest,setArtifactRequest]=useState<{path:string;nonce:number;line?:number;column?:number}>()
  const [fileImage,setFileImage]=useState<{url:string;name:string}>()
  const fileOpenSequence=useRef(0),fileOpenOwner=useRef('')
  useEffect(()=>()=>{if(fileImage)URL.revokeObjectURL(fileImage.url)},[fileImage])
  const autoPreviewRef=useRef(generalPreferences.autoPreview);autoPreviewRef.current=generalPreferences.autoPreview
  const [messageRetry,setMessageRetry]=useState<{message:ConversationMessage;regenerate:boolean}|null>(null)
  const [pendingRetry,setPendingRetry]=useState<{threadId:string;text:string;attachments:AttachmentRef[]}|null>(null)
  const refreshProjects = async () => {
    // An older list response must not overwrite a newer confirmed permission save.
    const sequence=++projectRefreshSequence.current,writes=new Map(projectPermissionWrites.current),value=await projectApi('')
    if(sequence!==projectRefreshSequence.current)return
    setProjects(value.projects.map((project:Project)=>{const saved=projectPermissionWrites.current.get(project.id);return saved&&saved!==writes.get(project.id)?{...project,permission_preset:saved}:project}));setProjectsLoaded(true)
  }
  useEffect(()=>{void refreshProjects().catch(e=>setError(String(e)))},[])
  useEffect(()=>{chatStorage().setItem('agent-project',runOptions.workspace_id)},[runOptions.workspace_id])
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false)
  const [threads, setThreads] = useState<Thread[]>([])
  const [activeId, setActiveId] = useState<string | null>(null)
  fileOpenOwner.current=JSON.stringify([runOptions.workspace_id,activeId])
  useEffect(()=>{fileOpenSequence.current++;setFileImage(undefined)},[runOptions.workspace_id,activeId])
  const [messages, setMessages] = useState<ConversationMessage[]>([])
  const [inspectOnly, setInspectOnly] = useState(false)
  const [view, setView] = useState<'chat' | 'trace'>('chat')
  const [terminalOpen,setTerminalOpen]=useState(false)
  const shellRef=useRef<ShellHandle>(null)
  const [fileReviewRequest,setFileReviewRequest]=useState<{project:string;thread:string|null;path:string;nonce:number}|null>(null)
  const [globalVoiceTarget,setGlobalVoiceTarget]=useState<HTMLDivElement|null>(null)
  const [editorDirty,setEditorDirty]=useState(false)
  const [events, setEvents] = useState<RunEvent[]>([])
  const eventBufferRef = useRef<RunEvent[]>([])
  const eventFrameRef = useRef<number | null>(null)
  const eventSeqRef = useRef(new Set<string>())
  const [running, setRunning] = useState(false)
  const [workflowBusy,setWorkflowBusy]=useState(false)
  const [workflowEpoch,setWorkflowEpoch]=useState(0)
  const [connection,setConnection]=useState<'connected'|'reconnecting'>('connected')
  const [terminalReceived,setTerminalReceived] = useState(false)
  const [browserPanelOpen,setBrowserPanelOpen]=useState(false)
  const [browserRequest,setBrowserRequest]=useState<{threadId:string|null;nonce:number}>()
  const browserRequestSeq=useRef(0)
  const [computerPanelOpen,setComputerPanelOpen]=useState(false)
  const [browserInputBusy,setBrowserInputBusy]=useState(false)
  const browserAutoOpenRef=useRef(true)
  const [liveStartedAt, setLiveStartedAt] = useState<number|null>(null)
  const [loadingThread, setLoadingThread] = useState(false)
  const [sidebarCollapsed, setSidebarCollapsed] = useState(isCompactViewport)
  useEffect(() => {
    const query = window.matchMedia('(max-width: 820px)')
    const adapt = () => { if (!window.workbenchDesktop && query.matches) setSidebarCollapsed(true) }
    query.addEventListener('change', adapt)
    return () => query.removeEventListener('change', adapt)
  }, [])
  const [error, setError] = useState('')
  const [modelInfo, setModelInfo] = useState<ModelInfo>({ provider: '检测中', model: 'model', configured: false })
  const [approval, setApproval] = useState<ApprovalRequest | null>(null)
  const [approvalBusy, setApprovalBusy] = useState(false)
  const [question, setQuestion] = useState<UserQuestionRequest | null>(null)
  const [questionBusy, setQuestionBusy] = useState(false)
  const [elicitations,setElicitations]=useState<ElicitationRequest[]>([])
  const [summaryCount, setSummaryCount] = useState(0)
  const [permissionSelection,setPermissionSelection]=useState<(PermissionPreset&{projectId:string})|null>(null)
  const [permissionSaving,setPermissionSaving]=useState(false)
  const permissionSaveRef=useRef(false)
  const selectedPermission=permissionSelection?.projectId===runOptions.workspace_id?permissionSelection:projectPermission(projects.find(p=>p.id===runOptions.workspace_id))
  const {permission_mode:permissionMode,full_access_approved:fullAccessApproved}=selectedPermission
  const permissionContextRef=useRef({projectId:runOptions.workspace_id,approved:fullAccessApproved})
  permissionContextRef.current={projectId:runOptions.workspace_id,approved:fullAccessApproved}
  const [executionMode, setExecutionMode] = useState<ExecutionMode>('ptc')
  const [scheduleNotifications,setScheduleNotifications]=useState<ScheduleNotice[]>([])
  const [scheduledTasks, setScheduledTasks] = useState<ScheduledTask[]>([])
  const [scheduledTaskBusyId, setScheduledTaskBusyId] = useState<string | null>(null)
  const [scheduledTaskError, setScheduledTaskError] = useState('')
  const runIdRef = useRef<string | null>(null)
  const controllerRef = useRef<AbortController | null>(null)
  const activeIdRef = useRef<string | null>(null)
  const conversationRef = useRef<HTMLDivElement | null>(null)
  const conversationContentRef = useRef<HTMLDivElement | null>(null)
  const followBottomRef = useRef(true)
  const [showJumpToBottom,setShowJumpToBottom] = useState(false)
  useEffect(()=>window.workbenchDesktop?.onOpenProject(()=>{if(!browserInputBusy&&!loadingThread)setProjectDialog(true)}),[browserInputBusy,loadingThread])
  useEffect(()=>window.workbenchDesktop?.onBeforeQuit?.(async()=>{try{await flushDrafts();return true}catch{return false}}),[])

  const activate = (id: string | null) => {
    releaseTimelineAnchor(conversationRef.current)
    followBottomRef.current = true
    setShowJumpToBottom(false)
    if (id) chatStorage().setItem("agent-thread", id)
    else chatStorage().removeItem("agent-thread")
    activeIdRef.current = id
    setActiveId(id)
  }

  const refreshThreads = useCallback(async (signal?: AbortSignal) => {
    const items = await fetchThreads(signal)
    setThreads(items.map(formatThread))
  }, [])

  const previouslyRunning=useRef(false)
  useEffect(()=>{
    const completed=previouslyRunning.current&&!running
    previouslyRunning.current=running
    if(completed&&activeId&&document.visibilityState==='visible')void markThreadOpened(activeId).then(()=>refreshThreads()).catch(()=>{})
  },[running,activeId,refreshThreads])

  const refreshScheduledTasks = useCallback(async (signal?: AbortSignal) => {
    const [tasks,notices]=await Promise.all([fetchScheduledTasks(signal),scheduleNotices()]);setScheduledTasks(tasks);setScheduleNotifications(notices)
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
    }, 3_000)
    return () => window.clearInterval(interval)
  }, [refreshScheduledTasks])

  useEffect(()=>{let disposed=false;const poll=async()=>{try{await refreshThreads();const id=activeIdRef.current;if(id&&!controllerRef.current){const detail=await fetchThread(id);if(!disposed&&id===activeIdRef.current&&!controllerRef.current){if(detail.active_run){void selectThreadLive(id,detail.active_run.id)}else{setMessages(current=>current.length===detail.messages.length&&current.every((m,index)=>m.id===detail.messages[index].id)?current:detail.messages)}}}}catch{}};const timer=setInterval(()=>void poll(),1500);return()=>{disposed=true;clearInterval(timer)}},[refreshThreads])
  const selectThreadLive=(id:string,rid:string)=>{if(activeIdRef.current!==id)return;void connectRun(rid,false)}

  const scrollToBottom = useCallback(() => {
    const container = conversationRef.current
    if (container&&!isTimelineAnchorLocked(container)&&followBottomRef.current) container.scrollTop = container.scrollHeight
  }, [])
  useEffect(scrollToBottom, [messages.length, events, running, scrollToBottom])
  useEffect(()=>{
    const container=conversationRef.current
    if(!container)return
    const released=()=>{const nearBottom=container.scrollHeight-container.scrollTop-container.clientHeight<64;followBottomRef.current=nearBottom;setShowJumpToBottom(!nearBottom)}
    container.addEventListener(TIMELINE_ANCHOR_RELEASED,released)
    return()=>{container.removeEventListener(TIMELINE_ANCHOR_RELEASED,released);releaseTimelineAnchor(container)}
  },[activeId,view])
  useEffect(() => {
    const content = conversationContentRef.current
    if (!content) return
    const observer = new ResizeObserver(scrollToBottom)
    observer.observe(content)
    return () => observer.disconnect()
  }, [activeId, view, messages.length, scrollToBottom])
  useEffect(()=>()=>{if(eventFrameRef.current!==null)cancelAnimationFrame(eventFrameRef.current)},[])

  const resetRun = () => {
    setElicitations([])
    browserAutoOpenRef.current=true
    setTerminalReceived(false)
    setInspectOnly(false)
    setLiveStartedAt(null)
    setConnection('connected')
    runIdRef.current=null
    controllerRef.current?.abort()
    controllerRef.current=null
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
  }

  const onEvent = useCallback((event: RunEvent) => {
    if(event.kind==='artifact_generated'&&event.file&&event.thread_id===activeIdRef.current&&autoPreviewRef.current){setArtifactRequest({path:event.file,nonce:Date.now()});shellRef.current?.open('editor')}
    if(event.kind==='mcp_app_created')shellRef.current?.open('apps')
    if(event.kind==='mcp_elicitation_required'&&event.elicitation_id&&event.run_id&&event.thread_id&&event.connector&&event.mode){const request:ElicitationRequest={id:event.elicitation_id,runId:event.run_id,threadId:event.thread_id,connector:event.connector,mode:event.mode,message:event.message||'',schema:event.schema,url:event.url,revision:event.revision??0,draft:event.draft||{},expiresAt:event.expires_at||''};setElicitations(current=>{const prior=current.find(r=>r.id===request.id);return prior&&prior.revision>request.revision?current:[...current.filter(r=>r.id!==request.id),request]})}
    if(event.kind==='mcp_elicitation_resolved'&&event.elicitation_id)setElicitations(current=>current.filter(r=>r.id!==event.elicitation_id))
    if(event.kind==='run_complete'||event.kind==='error')setElicitations([])
    if (event.seq !== undefined) {
      const key = `${event.run_id ?? ''}:${event.source_run_id ?? ''}:${event.seq}`
      if (eventSeqRef.current.has(key)) return
      eventSeqRef.current.add(key)
    }
    if (event.run_id) runIdRef.current = event.run_id
    if(event.kind==='tool_call' && event.tool?.startsWith('computer_')){setComputerPanelOpen(true);shellRef.current?.hideBrowser()}
    if(event.kind==='tool_call' && event.tool?.startsWith('browser_') && browserAutoOpenRef.current)setBrowserRequest({threadId:activeIdRef.current,nonce:++browserRequestSeq.current})
    if (event.kind !== 'run_complete'&&!event.recovery) {
      eventBufferRef.current.push(event)
      if (eventFrameRef.current === null) eventFrameRef.current = requestAnimationFrame(() => {
        eventFrameRef.current = null
        setEvents([...eventBufferRef.current])
      })
    }
    if (event.kind === 'run_started') {
      if (event.workspace) setRunOptions(current=>({...current,workspace:event.workspace}))
      if (event.model) setModelInfo(event.model)
      if (event.permission_mode) setPermissionSelection({projectId:permissionContextRef.current.projectId,permission_mode:event.permission_mode,full_access_approved:event.permission_mode==='full-access'&&permissionContextRef.current.approved})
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
        message.elapsed_ms = event.elapsed_ms ?? Math.max(0, ...eventBufferRef.current.map(item => item.at_ms ?? 0))
        message.run_trace = event.run_trace ?? { events: [...eventBufferRef.current], notes: [], tools: [], outputs: [] }
        setMessages((current) => current.some(item => item.id === message.id) ? current : [...current, message])
      }
      eventBufferRef.current = []
      setEvents([])
      setTerminalReceived(true)
      setRunning(false)
      void refreshThreads().catch(()=>{})
      setError('')
      if (typeof event.summary_count === 'number') setSummaryCount(event.summary_count)
    }
    if (event.kind === 'user_question_required' && event.question_request_id && event.call_id && event.questions) {
      setQuestion({ id: event.question_request_id, callId: event.call_id, questions: event.questions })
    }
    if (event.kind === 'approval_required' && event.approval_id && event.call_id && event.tool) {
      setApprovalBusy(false)
      setApproval({ id: event.approval_id, callId: event.call_id, tool: event.tool, summary: event.summary ?? event.tool, risk: event.risk ?? 'write', diff: event.diff, permissionRequest:event.permission_request,paths:event.permission_paths,network:event.network })
    }
    if(event.kind==='tool_result'&&event.call_id)setApproval(current=>current?.callId===event.call_id?null:current)
    if (event.kind === 'plugin_hook_async' && !['scheduled','running'].includes(event.status??'')) {
      setApproval(current=>current?.callId===event.receipt?.call_id?null:current)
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

  const run = async (value: string, memoryPreferences?: ChatMemoryPreferences, operation?:'compact',attachments:AttachmentRef[]=[],voice?:{request:VoiceTurn;accepted:(id:string)=>void}):Promise<boolean> => {
    if(voice&&(voice.request.signal.aborted||voice.request.threadId!==activeIdRef.current||voice.request.projectId!==runOptions.workspace_id||running||controllerRef.current)){return false}
    if(!projectsLoaded||permissionSaveRef.current){setError('项目权限正在读取或保存，请稍后发送。');return false}
    if(running){return addInput(value,'queue',attachments)}
    if(editorDirty){setError('请先保存或关闭未保存文件，再启动任务。');return false}
    resetRun()
    let id = activeIdRef.current
    const newThread=!id
    if (!id) {
      id = `thread-${crypto.randomUUID()}`
      if(memoryPreferences&&Object.keys(memoryPreferences).length){
        try{await memoryApi(`/threads/${encodeURIComponent(id)}/local-memory`,{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify(memoryPreferences)})}
        catch(caught){setError(String(caught));return false}
      }
    }
    const optimistic={...localMessage('user', value),attachments}
    setMessages((current) => [...current, optimistic])
    followBottomRef.current = true
    setShowJumpToBottom(false)
    setRunning(true)
    setLiveStartedAt(Date.now())
    runIdRef.current = null
    const controller = new AbortController()
    controllerRef.current = controller
    const selectedId=id
    return new Promise<boolean>(resolve=>{
      let accepted=false,acceptedId='',voiceAborted=voice?.request.signal.aborted===true
      const abortVoice=()=>{voiceAborted=true;if(acceptedId&&voice)void cancelVoiceTurn({projectId:voice.request.projectId,threadId:voice.request.threadId,root:''},acceptedId).catch(error=>setError(`语音停止回执未知：${error}`)).finally(()=>controller.abort())}
      voice?.request.signal.addEventListener('abort',abortVoice,{once:true})
      const receive=(event:RunEvent)=>{if(controllerRef.current===controller&&activeIdRef.current===selectedId&&!controller.signal.aborted)onEvent(event)}
      void (async()=>{try{
        await streamGraphRun(value,selectedId,permissionMode,fullAccessApproved,executionMode,receive,controller.signal,runOptions,state=>{if(controllerRef.current===controller)setConnection(state)},rid=>{accepted=true;acceptedId=rid;if(controllerRef.current===controller){runIdRef.current=rid;setMessages(current=>current.map(message=>message.id===optimistic.id?{...message,run_id:rid}:message));if(newThread){setThreads(current=>[formatThread({id:selectedId,title:value.slice(0,60)||'附件',workspace_id:runOptions.workspace_id}),...current.filter(t=>t.id!==selectedId)]);activate(selectedId)}}voice?.accepted(rid);if(voiceAborted&&voice)void cancelVoiceTurn({projectId:voice.request.projectId,threadId:voice.request.threadId,root:""},rid).catch(error=>setError(`语音停止回执未知：${error}`)).finally(()=>controller.abort());resolve(true)},operation,attachments,voice?{clientRequestId:voice.request.clientRequestId,singlePost:true}:undefined)
        await Promise.all([refreshThreads(),refreshScheduledTasks()])
      }catch(error){if(!controller.signal.aborted&&controllerRef.current===controller)setError(String(error))}
      finally{voice?.request.signal.removeEventListener('abort',abortVoice);if(!accepted){setMessages(current=>current.filter(m=>m.id!==optimistic.id));resolve(false)}if(controllerRef.current===controller){setRunning(false);controllerRef.current=null}}})()
    })
  }
  const voicePosting=useRef(false)
  const voiceAccepted=useRef<(runId:string,threadId:string)=>void>(()=>{})
  const submitVoiceTurn=async(request:VoiceTurn):Promise<{runId:string}>=>{
    if(!projectsLoaded||permissionSaveRef.current||request.signal.aborted||voicePosting.current||permissionMode==='full-access'&&!fullAccessApproved){throw Object.assign(Error('语音已停止或提交尚未确认'),{unsent:true})}
    voicePosting.current=true
    try{const result=await submitScopedVoiceTurn(request,permissionMode,executionMode);voiceAccepted.current(result.runId,request.threadId);return result}finally{voicePosting.current=false}
  }
  const cancelVoiceTurn=async(scope:VoiceScope,id:string)=>{
    const response=await fetch(`/api/runs/${encodeURIComponent(id)}`,{cache:'no-store'});if(!response.ok)throw Error('无法核对语音运行绑定');const bound=await response.json()
    if(bound.thread_id!==scope.threadId||bound.request.workspace_id!==scope.projectId)throw Error('语音运行不属于绑定聊天，拒绝取消')
    if(['running','waiting'].includes(bound.status))await cancelRun(id)
    if(activeIdRef.current===scope.threadId&&runIdRef.current===id){controllerRef.current?.abort();setRunning(false);setApproval(null);setQuestion(null)}
  }

  useEffect(()=>{
    if(!pendingRetry||pendingRetry.threadId!==activeId||loadingThread||running)return
    const pending=pendingRetry;setPendingRetry(null)
    void run(pending.text,undefined,undefined,pending.attachments).then(accepted=>{if(!accepted&&activeIdRef.current===pending.threadId)setReference({text:pending.text,attachments:pending.attachments,replace:true,nonce:Date.now()})})
  // Run only once after the fork's real scope/options have rendered. Reload never replays it.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  },[pendingRetry,activeId,loadingThread,running])

  const prepareMessageRetry=(message:ConversationMessage,regenerate:boolean)=>{
    const user=message.role==='user'?message:messages.find(item=>item.role==='user'&&item.run_id===message.run_id)
    if(user?.run_id)setMessageRetry({message:user,regenerate})
  }

  const addInput=async(value:string,mode:'queue'|'steer',attachments:AttachmentRef[]=[]):Promise<boolean>=>{
    const id=activeIdRef.current,rid=runIdRef.current;if(!id||!rid){setError('运行尚未建立，请稍后重试');return false}
    try{const item=await sendInput(id,rid,value,mode,attachments);if(item.status==='rejected'||item.status==='unknown'){if(activeIdRef.current===id)setError(item.error||'补充要求未确认，未自动重发');return false}return true}catch(error){if(activeIdRef.current===id)setError(String(error));return false}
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
      const detail=await fetchThread(activeIdRef.current||'',controller.signal).catch(()=>null)
      if(detail&&controllerRef.current===controller)setMessages(detail.messages)
      await followRun(rid,event=>{if(controllerRef.current===controller&&!controller.signal.aborted)onEvent(event)},controller.signal,-1,state=>{if(controllerRef.current===controller)setConnection(state)})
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
  voiceAccepted.current=(runId,threadId)=>{void refreshThreads();if(activeIdRef.current===threadId)void connectRun(runId,false)}

  const stopRun = async () => {
    try {
      if (!runIdRef.current) throw new Error('运行尚未建立，请稍后重试停止')
      await cancelRun(runIdRef.current)
      controllerRef.current?.abort()
      setRunning(false); setApproval(null); setQuestion(null)
    } catch (caught) { setError(String(caught)) }
  }

  const selectThread = async (id: string) => {
    setPendingRetry(null)
    setManagementView(null)
    if ((id===activeIdRef.current&&controllerRef.current&&!controllerRef.current.signal.aborted)||browserInputBusy) return
    const resetPermissions=consumeProjectPermissionReset(id)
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
        void markThreadOpened(id).then(()=>refreshThreads()).catch(()=>{})
        setPermissionSelection(resetPermissions?{...defaultPermission,projectId:detail.thread.workspace_id||'default'}:null)
        setRunOptions(detail.run_options ?? {...defaultOptions,workspace_id:detail.thread.workspace_id||'default'})
        setMessages(detail.messages)
        setSummaryCount(detail.memory.summary_count)
        if(detail.active_run){setRunning(true);runIdRef.current=detail.active_run.id;const start=Date.parse(detail.active_run.created_at);setLiveStartedAt(Number.isFinite(start)?start:Date.now());void followRun(detail.active_run.id,event=>{if(controllerRef.current===controller&&activeIdRef.current===id&&!controller.signal.aborted)onEvent(event)},controller.signal,-1,state=>{if(controllerRef.current===controller)setConnection(state)}).then(()=>{if(controllerRef.current===controller){setRunning(false);controllerRef.current=null}void refreshThreads()}).catch(error=>{if(controllerRef.current===controller&&!controller.signal.aborted)setError(String(error))})}
      }
    } catch (caught) {
      if (!controller.signal.aborted) setError(caught instanceof Error ? caught.message : '无法读取对话历史')
    } finally {
      if (activeIdRef.current === id) setLoadingThread(false)
      if(controllerRef.current===controller&&!runIdRef.current)controllerRef.current=null
    }
  }

  useEffect(() => {
    let live=true
    void(async()=>{const requested=new URLSearchParams(location.search).get('thread');if(requested){await selectThread(requested);return}const info=await window.workbenchDesktop?.getInfo();if(!live)return;if(info?.initialThread){await selectThread(info.initialThread);return}if(info?.windowMode==='quick'){await newProjectless();return}const last=chatStorage().getItem('agent-thread');if(last)await selectThread(last)})().catch(e=>{if(live)setError(String(e))})
    return () => {live=false;controllerRef.current?.abort()}
  }, [])
  useEffect(()=>window.workbenchDesktop?.onOpenThread?.(id=>{void selectThread(id)}),[])
  useEffect(()=>{
    const moved=(event:StorageEvent)=>{
      if(event.key===projectPermissionChangedKey&&event.newValue){
        try{const changed=JSON.parse(event.newValue);if(changed.projectId===permissionContextRef.current.projectId)setProjectsLoaded(false)}catch{return}
        void refreshProjects().catch(error=>setError(`项目权限读取失败：${error}`));return
      }
      const id=activeIdRef.current
      if(id&&event.key===projectPermissionResetPrefix+id&&event.newValue){resetRun();void selectThread(id)}
    }
    window.addEventListener('storage',moved);return()=>window.removeEventListener('storage',moved)
  },[])

  const newThread = (projectId: string = runOptions.workspace_id) => {
    setPendingRetry(null)
    setManagementView(null)
    if (browserInputBusy) return
    setRunOptions({...defaultOptions, workspace_id: projectId})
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

  const ensureVoiceThread=async()=>{
    if(activeIdRef.current){requestAnimationFrame(()=>window.dispatchEvent(new Event('nexus:start-voice')));return activeIdRef.current}
    const id=`thread-${crypto.randomUUID()}`
    const response=await fetch('/api/threads',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({id,workspace_id:runOptions.workspace_id})});const thread=await response.json();if(!response.ok)throw Error(thread.detail||'无法创建聊天')
    activate(id);setThreads(current=>[formatThread(thread),...current.filter(t=>t.id!==id)]);requestAnimationFrame(()=>requestAnimationFrame(()=>window.dispatchEvent(new Event('nexus:start-voice'))));return id
  }
  const newProjectless=async(detached=false)=>{
    if(!detached&&(browserInputBusy||loadingThread||editorDirty))throw Error('请先结束当前面板操作或保存文件草稿')
    if(!detached)await flushDrafts()
    const project=await projectApi('/projectless',{method:'POST'}) as Project
    setProjects(current=>[...current,project]);if(!detached)newThread(project.id)
    const id=`thread-${crypto.randomUUID()}`;const r=await fetch('/api/threads',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({id,workspace_id:project.id})});const thread=await r.json();if(!r.ok)throw Error(thread.detail||'无法创建无项目聊天');if(!detached)activate(id);setThreads(current=>[formatThread(thread),...current]);return id
  }
  useDesktopCommands(command=>{void(async()=>{
    if(command.command==='new-chat'){newThread();return}
    if(command.command==='search'){leaveSettings();setManagementView(null);window.dispatchEvent(new Event('nexus:search-chats'));return}
    if(command.command==='terminal'){shellRef.current?.open('terminal');return}
    if(command.command==='voice'){await ensureVoiceThread();return}
    if(command.command==='appshot'){
      const quick=command.appshotDestination==='quick'
      const id=quick?await newProjectless(true):command.appshotDestination==='new'||!activeIdRef.current?await newProjectless():activeIdRef.current
      const project=(await fetchThread(id)).thread.workspace_id||runOptions.workspace_id
      const call=async(action:string,body:unknown)=>{const r=await fetch(`/api/computer/${encodeURIComponent(id)}/${action}`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({workspace_id:project,...body as object})});const v=await r.json();if(!r.ok)throw Error(v.detail||'前台画面采集失败');return v}
      try{const inspected=await call('frontmost',{}),snapshot=inspected.result||inspected;const v=await call('reference',{app_id:snapshot.app_id,window_id:snapshot.window_id,revision:snapshot.revision});
        if(quick){const scope={projectId:project,threadId:id};const prior=await devApi(scope,'drafts/composer');const data={...(prior.data||{}),text:prior.data?.text?prior.data.text+'\n'+v.context:v.context,plugins:prior.data?.plugins||[],attachments:[...(prior.data?.attachments||[]),...attachmentRefs(v.attachments)]};await devApi(scope,'drafts/composer',{...devBody(scope,{root:prior.root,revision:prior.revision,data}),method:'PUT'});await window.workbenchDesktop?.openChatWindow?.({mode:'quick',threadId:id});}
        else setReference({text:v.context,attachments:attachmentRefs(v.attachments),nonce:Date.now()})
      }catch(error){if(quick)await window.workbenchDesktop?.openChatWindow?.({mode:'quick',threadId:id});else setComputerPanelOpen(true);throw error}finally{if(!quick)await window.workbenchDesktop?.showWindow?.()}
    }
  })().catch(e=>setError(String(e)))})
  useEffect(()=>{const open=(event:Event)=>{const detail=(event as CustomEvent<string|{threadId:string}>).detail;const id=typeof detail==='string'?detail:detail?.threadId;if(id)void selectThread(id)};window.addEventListener('nexus:voice-open-thread',open);return()=>window.removeEventListener('nexus:voice-open-thread',open)},[])

  const decideApproval = async (approved: boolean, scope: 'once' | 'run' | 'turn' | 'session' = 'once') => {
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
    if(permissionSaveRef.current||!projectsLoaded)return
    const projectId=runOptions.workspace_id,threadId=activeIdRef.current
    permissionSaveRef.current=true;setPermissionSaving(true);setError('')
    void projectApi('/'+encodeURIComponent(projectId)+'/permissions',{method:'PATCH',headers:{'Content-Type':'application/json'},body:JSON.stringify({permission_mode:mode,full_access_approved:mode==='full-access'&&approved})}).then((preset:PermissionPreset)=>{
      projectPermissionWrites.current.set(projectId,preset)
      try{localStorage.setItem(projectPermissionChangedKey,JSON.stringify({projectId,nonce:crypto.randomUUID()}))}catch{ /* The server remains the persistent authority. */ }
      setProjects(current=>current.map(project=>project.id===projectId?{...project,permission_preset:preset}:project))
      if(permissionContextRef.current.projectId===projectId&&activeIdRef.current===threadId)setPermissionSelection(null)
    }).catch(error=>setError(`项目权限保存失败：${error}`)).finally(()=>{permissionSaveRef.current=false;setPermissionSaving(false)})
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

  const developerPending=runOptions.isolation==='worktree'&&!runOptions.workspace
  useEffect(()=>{const receive=(event:Event)=>{const detail=(event as CustomEvent<{projectId:string;threadId:string|null;text:string;attachments?:AttachmentRef[]}>).detail;if(detail?.projectId===runOptions.workspace_id&&detail.threadId===activeIdRef.current)setReference({text:detail.text,attachments:detail.attachments,nonce:Date.now()})};window.addEventListener('nexus:artifact-annotation',receive);return()=>window.removeEventListener('nexus:artifact-annotation',receive)},[runOptions.workspace_id])
  const currentProject = projects.find(p=>p.id===runOptions.workspace_id)
  const selectedVariant=runOptions.model&&runOptions.model!==modelInfo.model?modelInfo.variants?.find(model=>model.model===runOptions.model):undefined
  const selectedSupportsImages=selectedVariant?.supports_images??modelInfo.supports_images
  const activeTitle = threads.find((thread) => thread.id === activeId)?.title
  const showConversation = Boolean(activeId || messages.length || running || error)
  useEffect(()=>{setUtility(null)},[runOptions.workspace_id,activeId])
  const openUtility=(tab:WorkspaceUtility)=>{leaveSettings();setManagementView(null);setUtility(tab)}
  const utilityContent=(tab:WorkspaceUtility)=>{
    if(tab==='task')return <><ThreadPermissions key={activeId||"new"} threadId={activeId}/><RuntimeOptions embedded key={`settings:${projects.map(p=>p.id).join()}:${JSON.stringify([modelInfo.model,modelInfo.variants,modelInfo.agent_model_selection])}`} projectless={currentProject?.projectless} value={runOptions} onChange={setRunOptions} running={running} bound={messages.length>0}/><div className="composer-task-mode"><strong>工具执行方式</strong><p>直接调用工具，或使用受限程序编排多步工具；两者沿用当前权限和审批。</p><button type="button" className="mode-button" disabled={running} onClick={()=>setExecutionMode(executionMode==='ptc'?'native':'ptc')}><Sparkles size={15}/>{executionMode==='ptc'?'PTC 程序调用':'原生工具调用'}</button></div></>
    if(tab==='project')return currentProject?<ProjectDirectories embedded key={currentProject.id} project={currentProject} onChanged={async changed=>{await refreshProjects();if(changed){newThread(currentProject.id);setWorkflowEpoch(v=>v+1)}}} disabled={running||loadingThread||editorDirty}/>:<p>请先打开项目文件夹。</p>
    if(tab==='environment')return <LocalEnvironmentEditor embedded key={runOptions.workspace_id+activeId} scope={{projectId:runOptions.workspace_id,threadId:activeId}} disabled={running||loadingThread||editorDirty}/>
    if(tab==='history')return <RunHistory embedded visible={utility==='history'} threadId={activeId} running={running} onFollow={(id,resume)=>{setUtility(null);void connectRun(id,resume)}} onInspect={id=>{setUtility(null);void inspectRun(id)}}/>
    if(tab==='workflow')return <><ChatWindowControls threadId={activeId}/>{activeId?<SessionWorkflows embedded key={activeId+workflowEpoch} threadId={activeId} isolation={runOptions.isolation==='worktree'?'worktree':'shared'} onCompact={async()=>{setUtility(null);await run('压缩当前会话上下文，保留原始运行和证据。',undefined,'compact')}} disabled={running||loadingThread||editorDirty||browserInputBusy} onBusy={setWorkflowBusy} onChanged={async id=>{await refreshThreads();if(activeIdRef.current===activeId){resetRun();await selectThread(id);setUtility(null);setWorkflowEpoch(value=>value+1)}}}/>:<p>创建聊天后可使用会话操作。</p>}</>
    if(tab==='remote')return activeId?<RemoteHandoff embedded key={activeId} threadId={activeId} disabled={running||loadingThread||editorDirty||browserInputBusy} onBusy={setWorkflowBusy}/>:<p>创建聊天后可预览远程交接。</p>
    return <MediaPanel embedded visible={utility==='media'} key={runOptions.workspace_id+activeId} projectId={runOptions.workspace_id} threadId={activeId} disabled={browserInputBusy||running||loadingThread||workflowBusy} onTranscript={text=>setReference({text,nonce:Date.now()})} onReference={(text,attachments)=>setReference({text,attachments,nonce:Date.now()})} assistantText={[...messages].reverse().find(message=>message.role==='assistant')?.content}/>
  }

  const openChatFile=useCallback(async(reference:FileReference)=>{
    if(editorDirty){setError('请先保存或关闭当前文件草稿，再打开交付文件。');return}
    const owner=fileOpenOwner.current,sequence=++fileOpenSequence.current
    const query={path:reference.path,...reference.runId?{run_id:reference.runId}:{}}
    const scope={projectId:runOptions.workspace_id,threadId:activeId}
    const current=()=>fileOpenOwner.current===owner&&sequence===fileOpenSequence.current
    try{
      const target=await devApi(scope,'file-target',undefined,query)
      if(!current())return
      if(reference.download||target.kind==='binary'||target.kind==='image'){
        const file=await devApi(scope,'file-download',undefined,{...query,version:target.version})
        if(!current())return
        const bytes=Uint8Array.from(atob(file.data),c=>c.charCodeAt(0)),url=URL.createObjectURL(new Blob([bytes],{type:file.mime_type}))
        if(target.kind==='image'&&!reference.download)setFileImage({url,name:file.name})
        else{const anchor=document.createElement('a');anchor.href=url;anchor.download=file.name;anchor.click();setTimeout(()=>URL.revokeObjectURL(url),1000)}
      }else{
        setArtifactRequest({path:target.path,line:reference.line,column:reference.column,nonce:performance.now()})
        shellRef.current?.open('editor')
      }
    }catch(error){if(current())setError(`无法打开交付文件：${String(error)}`)}
  },[runOptions.workspace_id,activeId,editorDirty])
  return (
    <main className="app-shell">
      <div className="window-titlebar-drag" aria-hidden="true"/>
      <NavigationRail unreadNotices={scheduleNotifications.filter(n=>!n.read&&!n.resolved).length} active={settingsSection?'settings':managementView || 'projects'} onSettings={()=>openSettings()} onManagement={openManagement} onProjects={() => {
        leaveSettings()
        setManagementView(null)
        if (isCompactViewport()) setSidebarCollapsed(managementView ? false : !sidebarCollapsed)
      }}/>
      {settingsSection?<SettingsSidebar section={settingsSection} onSection={openSettings} onBack={leaveSettings}/>:null}
      <div style={{display: settingsSection || managementView === 'scheduled' ? 'none' : 'contents'}}>
      <Sidebar
        managementView={managementView} onManagement={openManagement}
        projects={projects} projectId={runOptions.workspace_id} busy={loadingThread || browserInputBusy || workflowBusy}
        onProject={id=>newThread(id)} onOpenProject={()=>setProjectDialog(true)}
        onCloseProject={id=>{void projectApi('/'+id,{method:'DELETE'}).then(async()=>{await refreshProjects();if(id===runOptions.workspace_id)newThread(projects.find(p=>p.id!==id&&!p.closed)?.id || 'default')}).catch(e=>setError(String(e)))}}
        onProjectsChanged={async()=>{await Promise.all([refreshProjects(),refreshThreads()])}}
        onArchived={id=>{if(id===runOptions.workspace_id)newThread(id)}}
        onThreadArchived={id=>{if(id===activeId)newThread()}}
        threads={threads}
        activeId={activeId}
        onSelect={(id) => { void selectThread(id) }}
        onNew={()=>newThread()} onNewProjectless={()=>void newProjectless().catch(e=>setError(String(e)))}
        collapsed={sidebarCollapsed}
        onCollapse={() => setSidebarCollapsed((value) => !value)}
      />
      </div>
      <section className="workspace">
        <header className="workspace-header" style={{display:settingsSection?'none':undefined}}>
          {managementView !== 'scheduled' ? <button className="workspace-sidebar-toggle icon-button" data-app-shell-sidebar-trigger aria-label={sidebarCollapsed?'显示侧边栏':'隐藏侧边栏'} aria-expanded={!sidebarCollapsed} aria-controls="app-shell-sidebar" onClick={()=>setSidebarCollapsed(value=>!value)}>{sidebarCollapsed?<PanelLeftOpen size={16}/>:<PanelLeftClose size={16}/>}</button> : null}
          <div className="workspace-header-identity">
            {managementView?<strong>{managementView==='scheduled'?'定时任务':managementView==='skills'?'技能':'插件'}</strong>:<><button type="button" className="workspace-project-context" aria-label="当前项目" onClick={()=>openUtility('project')} title={currentProject?.path}><Folder size={15}/><span>{currentProject?.name||runOptions.workspace_id}</span><ChevronDown size={11}/></button><strong className="workspace-thread-title" title={activeTitle||'新任务'}>{activeTitle||'新任务'}</strong></>}

          </div>
          <div className="workspace-header-tools">
            {managementView?<button className="integration-button" onClick={()=>setManagementView(null)}>返回对话</button>:<>
              <ActionMenu label="更多聊天操作" className="icon-button" actions={[
                {id:'content',label:'打开内容标签',onSelect:()=>{const anchor=document.querySelector<HTMLButtonElement>('.workspace-header button[aria-label="添加内容面板"]');if(anchor)shellRef.current?.openChooser(anchor)}},
                {id:'task',label:utilityLabels.task,icon:<Settings2 size={15}/>,onSelect:()=>openUtility('task')},
                {id:'history',label:utilityLabels.history,icon:<History size={15}/>,onSelect:()=>openUtility('history')},
                {id:'workflow',label:utilityLabels.workflow,icon:<Workflow size={15}/>,onSelect:()=>openUtility('workflow')},
                {id:'remote',label:utilityLabels.remote,onSelect:()=>openUtility('remote')},
                {id:'project',label:utilityLabels.project,separator:true,icon:<Folder size={15}/>,onSelect:()=>openUtility('project')},
                {id:'environment',label:utilityLabels.environment,onSelect:()=>openUtility('environment')},
                {id:'browser',label:'浏览器',icon:<Globe size={15}/>,separator:true,onSelect:()=>{if(browserPanelOpen){browserAutoOpenRef.current=false;shellRef.current?.hideBrowser()}else{setComputerPanelOpen(false);shellRef.current?.open('browser')}}},
                {id:'computer',label:'桌面',icon:<Monitor size={15}/>,onSelect:()=>{setComputerPanelOpen(value=>!value);shellRef.current?.hideBrowser()}},
                {id:'terminal',label:'切换终端面板',disabled:developerPending,detail:terminalOpen?'隐藏当前终端':'打开或恢复终端',icon:<TerminalSquare size={15}/>,onSelect:()=>shellRef.current?.toggleTerminal()},
                {id:'content-toggle',label:contentPanelOpen?'隐藏内容面板':'显示内容面板',onSelect:()=>{const anchor=document.querySelector<HTMLButtonElement>('.workspace-header button[aria-label="添加内容面板"]');if(anchor)shellRef.current?.toggleContent(anchor)}},
                {id:'trace',label:view==='trace'?'返回对话':'查看运行轨迹',onSelect:()=>setView(view==='trace'?'chat':'trace')},
              ]}><Ellipsis size={18}/></ActionMenu>
              <ChatContext key={JSON.stringify([runOptions.workspace_id,activeId])} projectId={runOptions.workspace_id} threadId={activeId} projectName={currentProject?.name||runOptions.workspace_id} messages={messages} events={events} disabled={loadingThread||browserInputBusy||workflowBusy} running={running} sourceDisabled={!running&&editorDirty} onReview={()=>shellRef.current?.open('review')} onTrace={()=>setView('trace')} onHistory={()=>openUtility('history')} onSources={()=>openManagement('plugins')} onAddSource={()=>{const button=document.querySelector<HTMLButtonElement>('.composer button[aria-label="添加内容"]');if(!button||button.disabled||!button.getClientRects().length)return false;button.focus();button.click();return true}}/>
              <span className="workspace-header-divider" aria-hidden="true"/>
              <button type="button" className="icon-button" aria-label="添加内容面板" title="添加内容面板" disabled={loadingThread||browserInputBusy} onClick={event=>shellRef.current?.openChooser(event.currentTarget)}><SquarePlus size={19}/></button>
            </>}
          </div>
        </header>
        <div className="workspace-global-voice" ref={setGlobalVoiceTarget}/>
        <div className={`workspace-surface ${settingsSection?'workspace-surface--settings':''}`}>
        {settingsVisited?<div hidden={!settingsSection} className="settings-page-host"><SettingsPage visible={!!settingsSection} section={settingsSection||lastSettingsSection.current} modelInfo={modelInfo} onModelSettings={()=>setModelSettingsOpen(true)} scope={{projectId:runOptions.workspace_id,threadId:activeId}} onHistoryReferenced={scope=>{if(scope.projectId===runOptions.workspace_id&&scope.threadId===activeIdRef.current)leaveSettings()}}/></div>:null}
        {!settingsSection && managementView && managementView !== 'scheduled' ? <Integrations key={managementView + managementProjectId} page={managementView} projectLocked={loadingThread} projectId={managementProjectId} projects={projects} onPage={setManagementView} /> : null}
        {!settingsSection && managementView === 'scheduled' ? <ScheduledTaskList threadId={activeId} projectId={runOptions.workspace_id} threads={threads} notices={scheduleNotifications} onOpen={id=>{setManagementView(null);void selectThread(id)}} onRead={n=>{void readScheduleNotice(n.id).then(()=>refreshScheduledTasks()).catch(e=>setScheduledTaskError(String(e)))}} onCancel={task=>{setScheduledTaskBusyId(task.id);void cancelScheduledTask(task.id).then(()=>refreshScheduledTasks()).catch(e=>setScheduledTaskError(String(e))).finally(()=>setScheduledTaskBusyId(null))}} onSave={async(id,body)=>{setScheduledTaskBusyId(id||'new');try{await saveScheduledTask(id,body);await refreshScheduledTasks()}finally{setScheduledTaskBusyId(null)}}} tasks={scheduledTasks} busyId={scheduledTaskBusyId} error={scheduledTaskError} onToggle={task => {void toggleScheduledTask(task)}} onDelete={task => {void removeScheduledTask(task)}} onConversation={() => setManagementView(null)}/> : null}
        <div style={{display: settingsSection || managementView ? 'none' : 'contents'}}>
        {editorDirty?<div className="dev-notice">当前聊天有未保存文件，保存或关闭草稿后可发送任务。<button onClick={()=>shellRef.current?.open('editor')}>返回文件</button></div>:null}

        <WorkspaceShell apps={visible=><McpAppsPanel visible={visible} projectId={runOptions.workspace_id} threadId={activeId} onRun={rid=>{if(runIdRef.current===rid&&controllerRef.current)return;void connectRun(rid,false)}}/>} key={JSON.stringify([runOptions.workspace_id,activeId,workflowEpoch])} ref={shellRef} projectId={runOptions.workspace_id} threadId={activeId} disabled={running||loadingThread||workflowBusy} terminalDisabled={developerPending} editorDirty={editorDirty} browserRequest={browserRequest} onBrowserRequestHandled={nonce=>setBrowserRequest(value=>value?.nonce===nonce?undefined:value)} onBrowserClose={()=>{browserAutoOpenRef.current=false;setBrowserPanelOpen(false)}} onBrowserVisibility={setBrowserPanelOpen} onContentOpen={setContentPanelOpen} onTerminalOpen={setTerminalOpen} onReference={text=>{setReference({text,nonce:Date.now()});setView('chat')}}
          editor={visible=>currentProject&&!loadingThread?<FileEditor openRequest={artifactRequest} key={currentProject.id+activeId+workflowEpoch} project={currentProject} threadId={activeId} visible={visible&&!developerPending} disabled={running||loadingThread||workflowBusy} onDirty={setEditorDirty} onReview={path=>{setFileReviewRequest({project:runOptions.workspace_id,thread:activeId,path:path||'',nonce:Date.now()});shellRef.current?.open('review')}} onReference={path=>{setReference({path,nonce:Date.now()});setView('chat')}}/>:<p>请先打开项目文件夹。</p>}
          review={developerPending?<div className="dev-empty">独立工作目录将在首次任务启动时创建。</div>:<GitReview openRequest={fileReviewRequest?.project===runOptions.workspace_id&&fileReviewRequest.thread===activeId?fileReviewRequest:undefined} key={runOptions.workspace_id+activeId} projectId={runOptions.workspace_id} threadId={activeId} disabled={running||loadingThread||editorDirty} onReview={text=>{setReference({text,nonce:Date.now()});setView('chat')}}/>}
          browser={(expanded,onExpandedChange,visible)=><BrowserPanel visible={visible} expanded={expanded} onExpandedChange={onExpandedChange} supportsImages={selectedSupportsImages===true} onReference={(text,attachments)=>{setReference({text,attachments,nonce:Date.now()});setView('chat')}} key={JSON.stringify([runOptions.workspace_id,activeId])} threadId={activeId} workspaceId={runOptions.workspace_id} running={running} onClose={()=>{browserAutoOpenRef.current=false;setBrowserPanelOpen(false);shellRef.current?.hideBrowser()}} onInputBusy={setBrowserInputBusy}/>}
        >
        <div className={`workspace-panels ${computerPanelOpen?'workspace-panels--browser':''}`}><div className={`workspace-body ${!showConversation?'workspace-body--new':''}`}>
          {view === 'trace' ? <Trajectory key={activeId} messages={inspectOnly ? [] : messages} events={events} running={running} /> : (

          <div className="conversation-shell"><div className="conversation" id="conversation-viewport" ref={conversationRef} onScroll={event=>{
            const container=event.currentTarget
            if(isTimelineAnchorLocked(container))return
            const nearBottom=container.scrollHeight-container.scrollTop-container.clientHeight<64
            followBottomRef.current=nearBottom
            setShowJumpToBottom(!nearBottom)
          }}>
            {showConversation ? (
              <div className="conversation-content" ref={conversationContentRef}>
                {loadingThread ? <div className="history-loading">正在恢复 SQLite 对话记录…</div> : null}
                {messages.map((message) => message.role === 'user' ? (
                  <article className="user-message" aria-label="用户消息" key={message.id}><div className="user-message-bubble"><UserMessageContent content={message.content}/></div>{message.attachments?.length?<AttachmentList scope={{projectId:runOptions.workspace_id,threadId:activeId}} items={message.attachments}/>:null}<MessageActions key={JSON.stringify([runOptions.workspace_id,activeId,message.id])} role="user" content={message.content} createdAt={message.created_at} retryDisabled={running||loadingThread||workflowBusy||editorDirty||!message.run_id} onRetry={()=>prepareMessageRetry(message,false)}/></article>
                ) : (
                  <article className="assistant-message assistant-message--history" key={message.id}>
                      <ConversationRun scope={{projectId:runOptions.workspace_id,threadId:activeId}} trace={message.run_trace} elapsedMs={message.elapsed_ms} content={message.content} delivery={message.delivery} runId={message.run_id} onOpenFile={openChatFile} filesDisabled={running||loadingThread||workflowBusy||editorDirty}/>
                      <Verification events={message.run_trace?.events} />
                      <MessageActions key={JSON.stringify([runOptions.workspace_id,activeId,message.id])} role="assistant" content={message.content} retryDisabled={running||loadingThread||workflowBusy||editorDirty||!message.run_id||!messages.some(item=>item.role==='user'&&item.run_id===message.run_id)} onRetry={()=>prepareMessageRetry(message,true)}/>
                    </article>

                ))}
                {(running&&!terminalReceived) || events.length > 0 || error ? (
                  <article className="assistant-message assistant-message--live">
                    <ConversationRun scope={{projectId:runOptions.workspace_id,threadId:activeId}} events={events} running={running} startedAt={liveStartedAt} onOpenFile={openChatFile} filesDisabled={running||loadingThread||workflowBusy||editorDirty}/>
                    {error ? <div className="error-box">{error}</div> : null}
                  </article>
                ) : null}
              </div>
            ) : <Welcome threads={threads.filter(t=>t.workspace_id===runOptions.workspace_id)} onOpenThread={id=>void selectThread(id)} projectName={currentProject?.name || runOptions.workspace_id} onSuggestion={run} />}
          </div>
          <ConversationScrollbar containerRef={conversationRef} />
          {showJumpToBottom?<button className="conversation-jump" aria-label="返回底部" title="返回底部" onClick={()=>{releaseTimelineAnchor(conversationRef.current);followBottomRef.current=true;setShowJumpToBottom(false);scrollToBottom()}}><ArrowDown size={20}/></button>:null}
          </div>
          )}
          <div className="composer-wrap">
            {running&&connection==='reconnecting'?<div className="connection-state" role="status">连接中断，正在重新连接；后台任务继续运行。</div>:null}
            <MessageQueue projectId={runOptions.workspace_id} key={activeId||''} threadId={activeId} onChanged={()=>void refreshThreads()}/>

            {approval ? <div className="approval-card"><strong>{approval.permissionRequest?'允许额外访问？':`等待批准 · ${approval.tool}`}</strong><p>{approval.summary}</p>{approval.paths?.map((item,index)=><p key={index}>{item.access==='write'?'读写':'只读'}：<code>{item.path}</code></p>)}{approval.network?<p>网络访问</p>:null}{approval.diff ? <pre className="approval-diff">{approval.diff}</pre> : null}<div className="approval-actions"><button disabled={approvalBusy} onClick={() => void decideApproval(false)}>拒绝</button>{approval.permissionRequest?<><button className="approve-button" disabled={approvalBusy} onClick={()=>void decideApproval(true,'turn')}>允许本轮</button><button disabled={approvalBusy} onClick={()=>void decideApproval(true,'session')}>允许本聊天</button></>:<><button className="approve-button" disabled={approvalBusy} onClick={() => void decideApproval(true)}>批准一次</button>{permissionMode !== 'full-access' ? <button disabled={approvalBusy} onClick={() => void decideApproval(true, 'run')}>本次运行允许同类修改／相同命令</button> : null}</>}</div></div> : null}
            {question ? <UserQuestionCard request={question} busy={questionBusy} onSubmit={(answers) => void submitQuestionAnswer(answers)} /> : null}
            {elicitations.length?<section className="mcp-elicitations" aria-label="MCP请求">{elicitations.map(request=><McpElicitationCard key={request.id} request={request} onResolved={()=>setElicitations(current=>current.filter(r=>r.id!==request.id))}/>)}</section>:null}
            {view === 'trace' && error ? <div className="error-box">{error}</div> : null}
            {!loadingThread?<Composer projectless={currentProject?.projectless} onEnsureVoiceThread={ensureVoiceThread} onOpenThread={id=>void selectThread(id)} key={`composer:${runOptions.workspace_id}:${activeId||''}`}
              projectName={currentProject?.name || runOptions.workspace_id}
              plugins={projectPlugins.plugins}
              pluginsLoading={projectPlugins.loading}
              pluginsError={projectPlugins.error}
              onRefreshPlugins={projectPlugins.refresh}
              onManagePlugins={() => openManagement('plugins')}
              reference={reference}
              running={running}
              disabled={!projectsLoaded||permissionSaving||browserInputBusy||loadingThread||workflowBusy||(!running&&editorDirty)}
              draftScope={{projectId:runOptions.workspace_id,threadId:activeId}}
              onSteer={(text,attachments)=>addInput(text,'steer',attachments)}
              onSubmit={(text,preferences,attachments)=>run(text,preferences,undefined,attachments)}
              onVoiceTurn={submitVoiceTurn}
              onCancelVoiceTurn={cancelVoiceTurn}
              onOpenVoiceScreen={()=>{setComputerPanelOpen(true);shellRef.current?.hideBrowser()}}
              supportsImages={Boolean(selectedSupportsImages)}
              generalPreferences={generalPreferences}
              onStop={() => { void stopRun() }}
              compact={showConversation}
              modelName={runOptions.model||modelInfo.model}
              assistantText={[...messages].reverse().find(message=>message.role==='assistant')?.content}
              onModelSettings={() => setModelSettingsOpen(true)}
              permissionMode={permissionMode}
              fullAccessApproved={fullAccessApproved}
              onPermissionChange={changePermission}
              modelInfo={modelInfo}
              selectedModel={runOptions.model}
              onModelChange={model=>setRunOptions(current=>({...current,model}))}
              globalVoiceTarget={settingsSection||managementView?globalVoiceTarget:null}
              onRevealVoiceControls={()=>{leaveSettings();setManagementView(null)}}
              onConfigureSpeech={()=>openSettings('media')}
              onOpenUtility={openUtility}
            />:<div className="draft-status">正在读取聊天…</div>}
          </div>
        </div>
        {computerPanelOpen&&!managementView?<ComputerPanel key={`computer:${runOptions.workspace_id}:${activeId}`} threadId={activeId} workspaceId={runOptions.workspace_id} running={running} onClose={()=>setComputerPanelOpen(false)} onReference={(text,attachments)=>{setReference({text,attachments,nonce:Date.now()});setView('chat')}}/>:null}
        </div>
        </WorkspaceShell>
        </div>
        </div>
      </section>
      <DialogSurface open={!!fileImage} title={fileImage?.name||'图片预览'} onClose={()=>setFileImage(undefined)} className="delivery-image-preview">{fileImage?<img src={fileImage.url} alt={fileImage.name}/>:null}</DialogSurface>
      <WorkspaceUtilities key={runOptions.workspace_id} active={utility} onSelect={setUtility} onClose={()=>setUtility(null)} busy={workflowBusy} render={utilityContent}/>
      {projectDialog ? <OpenProject onClose={()=>setProjectDialog(false)} onOpen={project=>{setProjectDialog(false);setProjects(current=>[...current.filter(p=>p.id!==project.id),project]);void refreshProjects();newThread(project.id)}} /> : null}
      {modelSettingsOpen ? <ModelSettings running={running} onClose={() => setModelSettingsOpen(false)} onSaved={model=>{setModelInfo(model);setRunOptions(current=>!current.model||current.model===model.model||model.variants?.some(variant=>variant.model===current.model)?current:{...current,model:null})}} /> : null}
      {messageRetry&&activeId?<MessageRetry key={`${activeId}:${messageRetry.message.run_id}`} threadId={activeId} projectId={runOptions.workspace_id} isolation={runOptions.isolation==='worktree'?'worktree':'shared'} message={messageRetry.message} regenerate={messageRetry.regenerate} onClose={()=>setMessageRetry(null)} onPrepared={async(threadId,text,attachments)=>{setMessageRetry(null);await selectThread(threadId);void refreshThreads();if(activeIdRef.current!==threadId){setError(`重发分叉 ${threadId} 已保留；聊天已切换，请回原聊天核对重发。`);throw Error('聊天已切换，未自动发送')}setPendingRetry({threadId,text,attachments})}}/>:null}
      <LocalCompanion running={running} waiting={!!approval||!!question||elicitations.length>0} onShow={()=>{leaveSettings();setManagementView(null);setView('chat')}} onNew={()=>void newProjectless().catch(e=>setError(String(e)))} onVoice={()=>void ensureVoiceThread().catch(e=>setError(String(e)))}/>
    </main>
  )
}
