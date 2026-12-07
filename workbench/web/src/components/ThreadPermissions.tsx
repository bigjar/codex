import { useEffect, useState } from 'react'
import {
  isGlobalEventsConnected,
  subscribeSharedGlobalEvents,
} from '../lib/global-events'

type Grant = {
  scope: 'turn' | 'session'
  paths: { path: string; access: 'read' | 'write' }[]
  network: boolean
}

export function ThreadPermissions({ threadId }: { threadId: string | null }) {
  const [grants, setGrants] = useState<Grant[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    let active = true
    setGrants([])
    setError('')
    if (!threadId) return
    const refresh = async () => {
      try {
        const response = await fetch(`/api/threads/${encodeURIComponent(threadId)}/permissions`)
        const value = await response.json()
        if (!response.ok) throw Error(value.detail || '无法读取权限')
        if (active) {
          setGrants(value.grants || [])
          setError('')
        }
      } catch (e) {
        if (active) setError(String(e))
      }
    }
    void refresh()
    const unsubscribe = subscribeSharedGlobalEvents({
      onEvent(event) {
        if (
          event.kind === 'attention_changed' ||
          event.kind === 'runs_changed' ||
          event.kind === 'resync_required'
        ) {
          void refresh()
        }
      },
    })
    const timer = window.setInterval(() => {
      if (!isGlobalEventsConnected()) void refresh()
    }, 10_000)
    return () => {
      active = false
      unsubscribe()
      window.clearInterval(timer)
    }
  }, [threadId])

  if (!threadId) return null

  return (
    <section>
      <details className="thread-permissions">
        <summary>本聊天额外权限{grants.length ? ` · ${grants.length}` : ''}</summary>
        {grants.map((grant, index) => (
          <div key={index}>
            <strong>{grant.scope === 'session' ? '本聊天有效' : '本轮有效'}</strong>
            {grant.paths.map((item, i) => (
              <p key={i}>
                {item.access === 'write' ? '读写' : '只读'}：<code>{item.path}</code>
              </p>
            ))}
            {grant.network ? <p>网络访问</p> : null}
          </div>
        ))}
        {!grants.length ? (
          <p>没有额外授权。</p>
        ) : (
          <>
            <p>重启工作台后失效。撤销会停止依赖这些权限的命令。</p>
            <button
              disabled={busy}
              onClick={async () => {
                setBusy(true)
                setError('')
                try {
                  const response = await fetch(
                    `/api/threads/${encodeURIComponent(threadId)}/permissions`,
                    { method: 'DELETE' },
                  )
                  const value = await response.json()
                  if (!response.ok) throw Error(value.detail || '撤销失败')
                  setGrants(value.grants || [])
                } catch (e) {
                  setError(String(e))
                } finally {
                  setBusy(false)
                }
              }}
            >
              撤销本聊天额外权限
            </button>
          </>
        )}
        {error ? <p role="alert">{error}</p> : null}
      </details>
    </section>
  )
}
