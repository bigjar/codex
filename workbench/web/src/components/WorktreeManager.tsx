import { useState } from 'react'

type Preview = {id: string; root: string; status: string; source: string; diff: string; digest: string; setup: string[][]; source_clean: boolean; source_unchanged: boolean}
async function api(path: string, init?: RequestInit) {
  const response = await fetch('/api/runtime/worktrees' + path, init)
  const result = await response.json()
  if (!response.ok) throw new Error(result.detail ?? '操作失败')
  return result
}
export function WorktreeManager() {
  const [items, setItems] = useState<{id: string; root: string; status: string}[]>([])
  const [preview, setPreview] = useState<Preview | null>(null)
  const [reviewed, setReviewed] = useState(false)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState('')
  const refresh = async () => setItems((await api('')).worktrees)
  const act = async (action: string) => {
    if (!preview) return
    setBusy(true); setMessage('')
    try {
      const result = await api('/' + preview.id, {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({action, digest:preview.digest})})
      setMessage(`操作结束：${result.status}`); setPreview(null); setReviewed(false); await refresh()
    } catch (error) {setMessage(String(error)); setReviewed(false)} finally {setBusy(false)}
  }
  return <details onToggle={e => {if (e.currentTarget.open) void refresh().catch(error => setMessage(String(error)))}}><summary>独立工作目录管理</summary>
    <p>先预览差异和初始化命令。合入会修改源目录的工作文件，不自动提交；源目录有改动时会拒绝。</p>
    {items.length ? items.map(item => <div key={item.id}><span>{item.root} · {item.status} </span><button disabled={busy || item.status === 'removed'} onClick={() => {setReviewed(false); setPreview(null); void api('/' + item.id).then(setPreview).catch(error => setMessage(String(error)))}}>预览</button></div>) : <p>暂无托管目录</p>}
    {preview ? <div>
      <p>源目录：{preview.source} · {preview.source_clean && preview.source_unchanged ? '可核对合入' : '已有修改或版本变化'}</p>
      <pre style={{whiteSpace:'pre-wrap', overflowWrap:'anywhere'}}>{preview.diff || '没有文件差异'}</pre>
      <p>初始化命令：{preview.setup.length ? preview.setup.map(command => JSON.stringify(command)).join('\n') : '未配置'}</p>
      <small>初始化受项目沙箱限制；清理仅允许没有修改、未跟踪文件和忽略文件的目录。</small>
      <label><input type="checkbox" checked={reviewed} onChange={e => setReviewed(e.target.checked)} />已核对以上内容及操作影响</label>
      <div>{[['initialize','执行初始化'],['apply','合入源目录'],['retain','保留目录'],['remove','清理空净目录']].map(([action,label]) => <button key={action} disabled={busy || !reviewed || (action === 'initialize' && !preview.setup.length)} onClick={() => void act(action)}>{label}</button>)}</div>
    </div> : null}<p role="status">{message}</p>
  </details>
}
