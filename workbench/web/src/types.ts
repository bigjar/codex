export type RunOptions = { budget_tokens?: number | null; workspace_id: string; workspace?: string; workspace_source?: string; isolation: "shared" | "worktree"; review: boolean; acceptance: {description: string; kind: string; path: string; expected: string; target: string}[] }

export type Thread = {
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
  id: number | string
  role: 'user' | 'assistant'
  content: string
  created_at?: string
  elapsed_ms?: number
  run_trace?: RunTraceData
}

export type ThreadDetail = {
  run_options?: RunOptions
  thread: Omit<Thread, 'group' | 'time'>
  messages: ConversationMessage[]
  memory: {
    summary_count: number
    context_messages: number
  }
}

export type RunEvent = {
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
  risk?: 'write' | 'command'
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
  status?: NodeState | "completed" | "paused" | "needs_attention" | "cancelled" | "verified" | "failed" | "unverified" | "not_requested"
  criteria?: { description: string; status: string }[]
  review?: { verdict: string; feedback: string }
  message_id?: number
  elapsed_ms?: number
  run_trace?: RunTraceData
  parallel?: boolean
  batch_id?: string | null
  items?: PlanItem[]
}

export type PermissionMode = 'read-only' | 'workspace-write' | 'full-access'

export type ExecutionMode = 'native' | 'ptc'

export type NodeState = 'idle' | 'running' | 'complete' | 'error'

export type ModelInfo = {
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
  risk: 'write' | 'command'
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

export type ScheduledTask = {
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
  last_status: 'pending' | 'running' | 'success' | 'error' | 'paused'
  last_result: string | null
  last_thread_id: string | null
}
