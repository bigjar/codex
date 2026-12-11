import type { ExecutionMode, Permission as PermissionMode } from './generated/contracts'

export type RunOptions = { model?:string|null; budget_tokens?: number | null; full_access_approved?:boolean; permission_mode?:PermissionMode; workspace_id: string; workspace?: string; workspace_source?: string; isolation: "shared" | "worktree"; review: boolean; acceptance: {description: string; kind: string; path: string; expected: string; target: string}[] }

export type Thread = {
  read_state?: {firstUnread:{type:string;turnId?:string}|null;revision:string}|null
  active_run?: {id:string;status:string}
  pinned?: boolean
  archived?: boolean
  workspace_id?: string
  id: string
  title: string
  group: string
  time: string
  created_at?: string
  updated_at?: string
}

export type ConversationMessage = {
  delivery?: FileDelivery | null
  run_id?: string
  attachments?: import('./lib/attachments').AttachmentRef[]
  id: number | string
  role: 'user' | 'assistant'
  content: string
  created_at?: string
  elapsed_ms?: number
  run_trace?: RunTraceData
}

export type ThreadDetail = {
  active_run?: {id:string;status:string;created_at:string;request:RunOptions}|null
  run_options?: RunOptions
  thread: Omit<Thread, 'group' | 'time'>
  messages: ConversationMessage[]
  memory: {
    summary_count: number
    context_messages: number
  }
}

export type RunEvent = {
  delivery?: FileDelivery | null
  evaluation_id?: string
  handler_type?: string
  hook_job_id?: string
  plugin_name?: string
  receipt?: Record<string,unknown>
  phase_id?: string
  event_name?: string
  elicitation_id?: string
  connector?: {id:string;name?:string}
  mode?: 'form'|'url'
  schema?: ElicitationSchema
  url?: string
  revision?: number
  draft?: Record<string,unknown>
  expires_at?: string
  attachments?: import('./lib/attachments').AttachmentRef[]
  input_id?: string
  recovery?: boolean
  item_id?: string
  turn_id?: string
  phase?: 'commentary' | 'final_answer' | null
  source?: {plugin: string; connector: string; remote_tool: string}
  workspace?: string
  source_run_id?: string
  agent_id?: string
  parent_id?: string
  role?: string
  model_call_id?: string
  model_name?: string
  run_id?: string
  diff?: string | null
  usage?: Record<string, number>
  estimated?: boolean
  seq?: number
  at_ms?: number
  arguments?: unknown
  kind: string
  node?: string
  label?: string
  text?: string
  files?: string[]
  file?: string
  progress?: number
  result?: string
  steps?: string[]
  checks?: string[]
  message?: string
  model?: ModelInfo
  tools?: string[]
  call_id?: string
  tool?: string
  summary?: string
  requires_approval?: boolean
  approval_id?: string
  question_request_id?: string
  questions?: UserQuestion[]
  risk?: 'write' | 'command' | 'permissions'
  permission_request?: boolean
  permission_paths?: Array<{path:string;access:'read'|'write'}>
  network?: boolean
  approved?: boolean
  ok?: boolean
  thread_id?: string
  summary_count?: number
  summarized_messages?: number
  retained_messages?: number
  permission_mode?: PermissionMode
  execution_mode?: ExecutionMode
  round?: number
  decision?: 'answer' | 'tools'
  tool_count?: number
  context_messages?: number
  stage?: 'persist'
  status?: NodeState | "completed" | "paused" | "needs_attention" | "cancelled" | "verified" | "failed" | "unverified" | "not_requested" | "interrupted" | "blocked" | "scheduled" | "timed_out" | "revoked" | "budget_exhausted" | "pending" | "denied"
  criteria?: { description: string; status: string }[]
  review?: { verdict: string; feedback: string }
  message_id?: number | string
  elapsed_ms?: number
  run_trace?: RunTraceData
  parallel?: boolean
  batch_id?: string | null
  items?: PlanItem[]
}

export type FileDelivery = {
  version: number
  run_id?: string
  project_id?: string
  thread_id?: string
  workspace?: string
  limited?: boolean
  notice?: string
  verification?: {status:string}
  files: {path:string;name:string;size:number;change:'created'|'modified'}[]
  changes: {path:string;kind:'created'|'modified'|'deleted';diff?:string;additions?:number;deletions?:number}[]
}

export type DeliveryChecks = {
  run_id: string
  blockers?: {id:string;tool:string;reason:string}[]
  files: {path:string;role:'input'|'output';status:'verified'|'failed'|'changed'|'unverified'|'unavailable';verified_sha256?:string}[]
  checks: {id:string;path:string;tool:'artifact_open'|'run_command'|'file_equals';status:'passed'|'failed'|'unknown';reason?:string;retryable:boolean;rechecked?:boolean}[]
}

export type ElicitationField={type:'string'|'number'|'integer'|'boolean'|'array';title?:string;description?:string;default?:unknown;enum?:string[];enumNames?:string[];oneOf?:unknown;minLength?:number;maxLength?:number;minimum?:number;maximum?:number;format?:string;minItems?:number;maxItems?:number;items?:{enum:string[];enumNames?:string[]}}
export type ElicitationSchema={type:'object';properties:Record<string,ElicitationField>;required?:string[]}
export type ElicitationRequest={id:string;runId:string;threadId:string;connector:{id:string;name?:string};mode:'form'|'url';message:string;schema?:ElicitationSchema;url?:string;revision:number;draft:Record<string,unknown>;expiresAt:string}

export type {
  ActiveRunSummaryDto,
  ApiErrorResponseDto,
  DiagnosticsResponseDto,
  EventBusDiagnosticsDto,
  ExecutionMode,
  InspectPoolDiagnosticsDto,
  Permission as PermissionMode,
  ProjectPermissionPresetDto,
  RunStatusDto,
  StoreDiagnosticsDto,
} from './generated/contracts'

export type NodeState = 'idle' | 'running' | 'complete' | 'error'

export type ModelVariantInfo = {
  model: string
  reasoning_effort?: string | null
  context_tokens?: number | null
  output_tokens?: number | null
  supports_images?: boolean | null
  provider_id?: string | null
  provider_name?: string | null
}

export type ModelProviderInfo = {
  id: string
  name: string
  preset?: string | null
  base_url: string
  has_api_key: boolean
  protocol: 'chat' | 'responses'
  streaming: boolean
  stream_usage: boolean
  supports_images: boolean
  reasoning_effort?: string | null
  chat_output_tokens_field: 'max_tokens' | 'max_completion_tokens'
  context_tokens: number
  output_tokens: number
  models: ModelVariantInfo[]
}

export type ModelInfo = {
  variants?: ModelVariantInfo[]
  providers?: ModelProviderInfo[]
  default_provider_id?: string | null
  agent_model_selection?: boolean
  reasoning_effort?: string | null
  chat_output_tokens_field?: 'max_tokens' | 'max_completion_tokens'
  supports_images?: boolean
  provider: string
  model: string
  configured: boolean
}

export type ToolActivity = {
  callId: string
  tool: string
  summary: string
  round: number
  status: 'running' | 'waiting' | 'success' | 'error' | 'denied'
  parallel?: boolean
  batchId?: string | null
}

export type PlanItem = {
  content: string
  status: 'pending' | 'in_progress' | 'completed'
}

export type ToolOutputStream = {
  callId: string
  tool: string
  summary: string
  content: string
  status: 'running' | 'success' | 'error'
}

export type RunTraceData = {
  events?: RunEvent[]
  notes: string[]
  tools: ToolActivity[]
  outputs: ToolOutputStream[]
  plan?: PlanItem[]
}

export type AgentRound = {
  round: number
  status: NodeState
  decision?: 'answer' | 'tools'
  toolCount?: number
}

export type ApprovalRequest = {
  diff?: string | null
  id: string
  callId: string
  tool: string
  summary: string
  risk: 'write' | 'command' | 'permissions'
  permissionRequest?: boolean
  paths?: Array<{path:string;access:'read'|'write'}>
  network?: boolean
}

export type UserQuestion = {
  id: string
  question: string
  header: string
  options: Array<{ label: string; description?: string }>
}

export type UserQuestionRequest = {
  id: string
  callId: string
  questions: UserQuestion[]
}

export type ScheduleNotice = {id:string;schedule_id:string;name:string;thread_id:string;run_id:string|null;reason:string;status:string;result:string;created_at:string;read:boolean;resolved?:boolean}

export type ScheduledTask = {
  kind?: 'heartbeat'|'cron'
  target_thread_id?: string|null
  permission_mode?: 'read-only'|'workspace-write'
  budget_seconds?:number
  budget_tokens?:number
  notification_policy?: 'changes'|'failed_runs_only'|'all'
  stop_on_success?:boolean
  monitor_state_enabled?:boolean
  last_monitor_state?:{key:string;status:'watching'|'completed'|'error'|'action_required';summary:string}|null
  last_monitor_error?:string|null
  revision?:number
  last_run_id?:string|null
  workspace_binding?:{workspace_id:string;workspace:string;isolation:string}
  id: string
  name: string
  prompt: string
  schedule_type: 'once' | 'cron'
  run_at: string | null
  cron: string | null
  timezone: string
  next_run_at: string | null
  enabled: boolean
  created_at: string
  updated_at: string
  last_run_at: string | null
  last_status: 'pending' | 'running' | 'success' | 'error' | 'paused' | 'deferred' | 'interrupted' | 'cancelled' | 'timed_out'
  last_result: string | null
  last_thread_id: string | null
}
