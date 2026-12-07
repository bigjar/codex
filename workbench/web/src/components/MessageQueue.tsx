import { useEffect, useState } from 'react'
import { attachmentRefs, type AttachmentRef } from '../lib/attachments'
import {
  isGlobalEventsConnected,
  subscribeSharedGlobalEvents,
} from '../lib/global-events'
import { AttachmentEditor, AttachmentList } from './Attachments'

type Input = {
  attachments?: AttachmentRef[]
  id: string
  text: string
  mode: string
  status: string
  revision: number
  order: number
  error?: string
}

export async function sendInput(
  thread: string,
  run: string,
  text: string,
  mode: 'queue' | 'steer',
  attachments: AttachmentRef[] = [],
) {
  const body = JSON.stringify({
    input_id: crypto.randomUUID(),
    run_id: run,
    text,
    mode,
    attachments: attachmentRefs(attachments),
  })
  let last: unknown
  for (let attempt = 0; attempt < 10; attempt++) {
    try {
      const response = await fetch(`/api/threads/${encodeURIComponent(thread)}/inputs`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body,
      })
      const result = await response.json()
      if (!response.ok) {
        throw Object.assign(Error(result.detail || '消息未接收'), {
          permanent: response.status < 500,
        })
      }
      if (result.status !== 'delivering') return result as Input
      last = Error('补充输入仍在确认，请查看消息队列，勿重复发送')
    } catch (error) {
      if ((error as { permanent?: boolean }).permanent) throw error
      last = error
    }
    await new Promise((resolve) => setTimeout(resolve, 300))
  }
  throw last || Error('输入结果未确认，请查看消息队列')
}

export function MessageQueue({
  threadId,
  onChanged,
  projectId,
}: {
  projectId: string
  threadId: string | null
  onChanged: () => void
}) {
  const [items, setItems] = useState<Input[]>([])
  const [paused, setPaused] = useState('')
  const [error, setError] = useState('')
  const [edit, setEdit] = useState<string | null>(null)
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [attachments, setAttachments] = useState<AttachmentRef[]>([])
  const [attachmentBusy, setAttachmentBusy] = useState(false)

  const scope = { projectId, threadId }
  const base = `/api/threads/${encodeURIComponent(threadId || '')}/inputs`

  const merge = (incoming: Input[]) => {
    if (!Array.isArray(incoming)) return
    setItems((current) => {
      const all = new Map(current.map((m) => [m.id, m]))
      for (const item of incoming) {
        const old = all.get(item.id)
        if (!old || item.revision >= old.revision) all.set(item.id, item)
      }
      return [...all.values()].sort((a, b) => a.order - b.order)
    })
  }

  useEffect(() => {
    let alive = true
    setItems([])
    setPaused('')
    if (!threadId) return
    const load = async () => {
      try {
        const response = await fetch(base)
        if (!response.ok) return
        const result = await response.json()
        if (alive) {
          merge(result.messages)
          setPaused(result.control?.paused ? result.control.reason || '队列已暂停' : '')
        }
      } catch {
        /* Transient poll errors recover on the next push event. */
      }
    }
    void load()
    const unsubscribe = subscribeSharedGlobalEvents({
      onEvent(event) {
        if (
          event.kind === 'queue_changed' ||
          event.kind === 'runs_changed' ||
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
      alive = false
      unsubscribe()
      window.clearInterval(timer)
    }
  }, [base, threadId])

  async function change(path: string, method: string, body: unknown) {
    setBusy(true)
    setError('')
    try {
      const response = await fetch(base + path, {
        method,
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      })
      const result = await response.json()
      if (!response.ok) throw Error(result.detail || '队列操作失败')
      if (result.messages) merge(result.messages)
      else if (result.id) merge([result])
      setEdit(null)
      onChanged()
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }

  function reorder(item: Input, direction: number) {
    const pending = items.filter((m) => m.status === 'pending')
    const index = pending.findIndex((m) => m.id === item.id)
    const target = index + direction
    if (target < 0 || target >= pending.length) return
    ;[pending[index], pending[target]] = [pending[target], pending[index]]
    void change('/reorder', 'POST', {
      items: pending.map((m) => ({ id: m.id, revision: m.revision })),
    })
  }

  const visible = items.filter((m) =>
    ['pending', 'sending', 'unknown', 'rejected'].includes(m.status),
  )
  if (!visible.length) return null

  return (
    <section className="message-queue" aria-label="消息队列">
      <header>
        <strong>消息队列 · {visible.length}</strong>
        {paused ? (
          <>
            <span>{paused}</span>
            <button disabled={busy} onClick={() => void change('/resume', 'POST', {})}>
              核对后恢复队列
            </button>
          </>
        ) : (
          <small>前一轮成功后依次发送，沿用提交时的目录与权限</small>
        )}
      </header>
      {visible.map((item, index) => (
        <article key={item.id}>
          <span>
            {item.status === 'pending'
              ? '待发送'
              : item.status === 'sending'
                ? '正在发送'
                : item.status === 'unknown'
                  ? '结果未确认'
                  : '未被内核接收'}
          </span>
          {edit === item.id ? (
            <>
              <textarea
                aria-label="编辑排队消息"
                value={text}
                onChange={(e) => setText(e.target.value)}
              />
              <AttachmentEditor
                scope={scope}
                items={attachments}
                onChange={(next) => setAttachments(attachmentRefs(next))}
                disabled={busy}
                onBusyChange={setAttachmentBusy}
              />
            </>
          ) : (
            <>
              <p>{item.text}</p>
              {item.attachments?.length ? (
                <AttachmentList scope={scope} items={item.attachments} />
              ) : null}
            </>
          )}
          {item.error ? <small>{item.error}</small> : null}
          {['pending', 'rejected'].includes(item.status) ? (
            <div>
              {edit === item.id ? (
                <button
                  disabled={busy || attachmentBusy || (!text.trim() && !attachments.length)}
                  onClick={() =>
                    void change('/' + item.id, 'PATCH', {
                      revision: item.revision,
                      text,
                      attachments: attachmentRefs(attachments),
                    })
                  }
                >
                  保存消息
                </button>
              ) : (
                <button
                  disabled={busy}
                  onClick={() => {
                    setEdit(item.id)
                    setText(item.text)
                    setAttachments(item.attachments || [])
                  }}
                >
                  编辑
                </button>
              )}
              <button
                disabled={busy}
                onClick={() => void change('/' + item.id, 'DELETE', { revision: item.revision })}
              >
                删除
              </button>
              {index > 0 && item.status === 'pending' ? (
                <button disabled={busy} onClick={() => reorder(item, -1)}>
                  上移
                </button>
              ) : null}
              {index < visible.length - 1 && item.status === 'pending' ? (
                <button disabled={busy} onClick={() => reorder(item, 1)}>
                  下移
                </button>
              ) : null}
            </div>
          ) : null}
        </article>
      ))}
      {error ? <p role="alert">{error}</p> : null}
    </section>
  )
}
