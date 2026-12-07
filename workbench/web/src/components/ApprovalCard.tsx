import type { ApprovalRequest, PermissionMode } from '../types'

interface ApprovalCardProps {
  approval: ApprovalRequest
  busy: boolean
  permissionMode: PermissionMode
  onDecide: (approved: boolean, scope?: 'once' | 'run' | 'turn' | 'session') => void
}

export function ApprovalCard({
  approval,
  busy,
  permissionMode,
  onDecide,
}: ApprovalCardProps) {
  return (
    <div className="approval-card">
      <strong>
        {approval.permissionRequest ? '允许额外访问？' : `等待批准 · ${approval.tool}`}
      </strong>
      <p>{approval.summary}</p>
      {approval.paths?.map((item, index) => (
        <p key={index}>
          {item.access === 'write' ? '读写' : '只读'}：<code>{item.path}</code>
        </p>
      ))}
      {approval.network ? <p>网络访问</p> : null}
      {approval.diff ? <pre className="approval-diff">{approval.diff}</pre> : null}
      <div className="approval-actions">
        <button disabled={busy} onClick={() => onDecide(false)}>
          拒绝
        </button>
        {approval.permissionRequest ? (
          <>
            <button
              className="approve-button"
              disabled={busy}
              onClick={() => onDecide(true, 'turn')}
            >
              允许本轮
            </button>
            <button disabled={busy} onClick={() => onDecide(true, 'session')}>
              允许本聊天
            </button>
          </>
        ) : (
          <>
            <button className="approve-button" disabled={busy} onClick={() => onDecide(true)}>
              批准一次
            </button>
            {permissionMode !== 'full-access' ? (
              <button disabled={busy} onClick={() => onDecide(true, 'run')}>
                本次运行允许同类修改／相同命令
              </button>
            ) : null}
          </>
        )}
      </div>
    </div>
  )
}
