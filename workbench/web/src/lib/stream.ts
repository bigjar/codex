import type { RunOptions, ExecutionMode, PermissionMode, RunEvent, ScheduledTask, ThreadDetail } from '../types'

export async function streamGraphRun(
  prompt: string,
  threadId: string,
  permissionMode: PermissionMode,
  fullAccessApproved: boolean,
  executionMode: ExecutionMode,
  onEvent: (event: RunEvent) => void,
  signal?: AbortSignal,
  options?: RunOptions,
) {
  const response = await fetch('/api/runs/stream', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      ...options,
      prompt,
      thread_id: threadId,
      permission_mode: permissionMode,
      full_access_approved: fullAccessApproved,
      execution_mode: executionMode,
    }),
    signal,
  })
  if (!response.ok || !response.body) {
    const payload = await response.json().catch(() => ({}))
    throw new Error(typeof payload.detail === 'string' ? payload.detail : '任务设置无效或服务暂时不可用')
  }

  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  while (true) {
    const { value, done } = await reader.read()
    buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
    const lines = buffer.split('\n')
    buffer = lines.pop() ?? ''
    for (const line of lines) {
      if (line.trim()) onEvent(JSON.parse(line) as RunEvent)
    }
    if (done) break
  }
  if (buffer.trim()) onEvent(JSON.parse(buffer) as RunEvent)
}

export async function resolveToolApproval(approvalId: string, approved: boolean, scope: 'once' | 'run' = 'once') {
  const response = await fetch(`/api/approvals/${approvalId}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ approved, scope }),
  })
  if (!response.ok) {
    const payload = await response.json().catch(() => ({}))
    throw new Error(payload.detail ?? '审批请求处理失败')
  }
}

export async function answerUserQuestion(questionRequestId: string, answers: Record<string, string>) {
  const response = await fetch(`/api/questions/${questionRequestId}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ answers }),
  })
  if (!response.ok) {
    const payload = await response.json().catch(() => ({}))
    throw new Error(payload.detail ?? '提交回答失败')
  }
}

export async function fetchThreads(signal?: AbortSignal) {
  const response = await fetch('/api/threads', { signal })
  if (!response.ok) throw new Error('无法读取对话列表')
  const payload = await response.json() as { threads: ThreadDetail['thread'][] }
  return payload.threads
}

export async function fetchThread(threadId: string, signal?: AbortSignal) {
  const response = await fetch(`/api/threads/${encodeURIComponent(threadId)}`, { signal })
  if (!response.ok) throw new Error(response.status === 404 ? '对话不存在' : '无法读取对话历史')
  return response.json() as Promise<ThreadDetail>
}

export async function fetchScheduledTasks(signal?: AbortSignal) {
  const response = await fetch('/api/scheduled-tasks', { signal })
  if (!response.ok) throw new Error('无法读取定时任务列表')
  const payload = await response.json() as { tasks: ScheduledTask[] }
  return payload.tasks
}

export async function setScheduledTaskEnabled(taskId: string, enabled: boolean) {
  const response = await fetch(`/api/scheduled-tasks/${encodeURIComponent(taskId)}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ enabled }),
  })
  const payload = await response.json().catch(() => ({}))
  if (!response.ok) throw new Error(payload.detail ?? '无法更新定时任务')
  return payload.task as ScheduledTask
}

export async function deleteScheduledTask(taskId: string) {
  const response = await fetch(`/api/scheduled-tasks/${encodeURIComponent(taskId)}`, {
    method: 'DELETE',
  })
  const payload = await response.json().catch(() => ({}))
  if (!response.ok) throw new Error(payload.detail ?? '无法删除定时任务')
}

export async function followRun(runId: string, onEvent: (event: RunEvent) => void, signal?: AbortSignal, after = -1) {
  const response = await fetch(`/api/runs/${encodeURIComponent(runId)}/events?after=${after}`, { signal })
  if (!response.ok || !response.body) throw new Error('无法连接运行记录')
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  while (true) {
    const { value, done } = await reader.read()
    buffer += decoder.decode(value ?? new Uint8Array(), { stream: !done })
    const lines = buffer.split('\n'); buffer = lines.pop() ?? ''
    for (const line of lines) if (line.trim()) onEvent(JSON.parse(line) as RunEvent)
    if (done) break
  }
  if (buffer.trim()) onEvent(JSON.parse(buffer) as RunEvent)
}

export async function cancelRun(runId: string) {
  const response = await fetch(`/api/runs/${encodeURIComponent(runId)}/cancel`, { method: 'POST' })
  if (!response.ok) throw new Error('未能确认任务停止')
}

export async function resumeRun(runId: string, budgetTokens: number | null = null): Promise<string> {
  const response = await fetch(`/api/runs/${encodeURIComponent(runId)}/resume`, { method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({budget_tokens: budgetTokens}) })
  const result = await response.json()
  if (!response.ok) throw new Error(result.detail ?? '恢复失败')
  return result.run_id
}
