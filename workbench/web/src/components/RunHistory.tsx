import { useEffect, useState } from 'react'
import {
  isGlobalEventsConnected,
  subscribeSharedGlobalEvents,
} from '../lib/global-events'

type Run = { id: string; status: string; result: string | null; usage: string }

const labels: Record<string, string> = {
  running: '进行中',
  waiting: '等待输入',
  completed: '已完成',
  failed: '失败',
  interrupted: '已中断',
  cancelled: '已取消',
  paused: '预算暂停',
  needs_attention: '待处理',
}

export function RunHistory({
  threadId,
  running,
  onFollow,
  onInspect,
  embedded = false,
  visible = true,
}: {
  threadId: string | null
  running: boolean
  onFollow: (id: string, resume: boolean) => void
  onInspect: (id: string) => void
  embedded?: boolean
  visible?: boolean
}) {
  const [runs, setRuns] = useState<Run[]>([])
  const [error, setError] = useState('')

  useEffect(() => {
    if (!threadId) {
      setRuns([])
      return
    }
    if (!visible) return
    const controller = new AbortController()
    const load = async () => {
      try {
        const response = await fetch(`/api/runs?thread_id=${encodeURIComponent(threadId)}`, {
          signal: controller.signal,
        })
        if (!response.ok) throw new Error('无法读取运行状态')
        const data = await response.json()
        setRuns(data.runs)
        setError('')
      } catch (e) {
        if (!controller.signal.aborted) setError(String(e))
      }
    }
    void load()
    const unsubscribe = subscribeSharedGlobalEvents({
      onEvent(event) {
        if (
          event.kind === 'runs_changed' ||
          event.kind === 'threads_changed' ||
          event.kind === 'resync_required'
        ) {
          void load()
        }
      },
    })
    const timer = window.setInterval(() => {
      if (!isGlobalEventsConnected()) void load()
    }, 10_000)
    return () => {
      controller.abort()
      unsubscribe()
      window.clearInterval(timer)
    }
  }, [threadId, visible])

  if (!threadId || (!runs.length && !error)) {
    return embedded ? (
      <p className="surface-empty">暂无运行记录。发送任务后可在这里查看和恢复。</p>
    ) : null
  }

  return (
    <details open={embedded || undefined} className="run-history">
      <summary>运行记录与恢复 · {runs.length}</summary>
      {error ? <p>{error}</p> : null}
      {runs.map((run) => {
        const active = ['running', 'waiting'].includes(run.status)
        const usage = JSON.parse(run.usage || '{}') as Record<string, number>
        return (
          <div key={run.id} className="run-history-row">
            <span>
              {labels[run.status] ?? run.status} · {run.id.slice(-8)} · {usage.model_calls ?? 0}{' '}
              次模型调用
            </span>
            <button disabled={running} onClick={() => onInspect(run.id)}>
              查看记录
            </button>
            {run.status !== 'completed' ? (
              <button disabled={running} onClick={() => onFollow(run.id, !active)}>
                {active ? '接入运行' : '继续任务'}
              </button>
            ) : null}
          </div>
        )
      })}
    </details>
  )
}
