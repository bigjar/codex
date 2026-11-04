import { useState } from 'react'
import './SessionWorkflows.css'

type Action='fork'|'revert'|'handoff'
type Isolation='shared'|'worktree'
type Operation={id:string;status:string;result?:{thread_id:string};error?:string;worktree?:{root:string};native_result?:{id:string}}
type State={checkpoints:{run_id:string;prompt:string;created_at:string}[];operations:Operation[];lock:{status:string}|null}
type Preview={digest:string;from:string;project_source:string;retained_runs:number;visible_runs:number;file_effect:string;history_effect:string;git:{base?:string;source_dirty?:boolean;execution_dirty?:boolean}|null}
type Props={threadId:string;isolation:Isolation;disabled:boolean;onBusy:(value:boolean)=>void;onChanged:(id:string)=>Promise<void>;onCompact:()=>Promise<void>;embedded?:boolean}
async function api(id:string,path:string,body?:unknown){
  const response=await fetch(`/api/threads/${encodeURIComponent(id)}/workflow${path}`,body===undefined?undefined:{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)})
  const value=await response.json();if(!response.ok)throw Error(value.detail||'会话操作失败');return value
}
export function SessionWorkflows({threadId,isolation,disabled,onBusy,onChanged,onCompact,embedded=false}:Props){
  const [state,setState]=useState<State|null>(null)
  const [action,setAction]=useState<Action>('fork')
  const [target,setTarget]=useState<Isolation>(isolation)
  const [before,setBefore]=useState('')
  const [transferChanges,setTransferChanges]=useState(true)
  const [preview,setPreview]=useState<Preview|null>(null)
  const [operationId,setOperationId]=useState('')
  const [reviewed,setReviewed]=useState(false)
  const [busy,setBusy]=useState(false)
  const [error,setError]=useState('')
  const [title,setTitle]=useState('')
  const [compactReviewed,setCompactReviewed]=useState(false)
  const clear=()=>{setPreview(null);setReviewed(false);setError('')}
  const refresh=async()=>setState(await api(threadId,''))
  const request={action,isolation:action==='revert'?isolation:target,before_run_id:action==='handoff'?null:before||null,...(action==='handoff'?{transfer_changes:transferChanges}:{})}
  const locked=!!state?.lock&&state.lock.status!=='completed'
  const rename=async()=>{
    if(busy||disabled||locked||!title.trim())return
    setBusy(true);onBusy(true);setError('')
    try{const response=await fetch(`/api/runtime/threads/${encodeURIComponent(threadId)}`,{method:'PATCH',headers:{'content-type':'application/json'},body:JSON.stringify({title:title.trim(),operation_id:crypto.randomUUID()})});const value=await response.json();if(!response.ok)throw Error(value.detail||'重命名失败');await onChanged(threadId)}
    catch(error){setError(`${String(error)}，请刷新核对操作记录。`);await refresh().catch(()=>{})}
    finally{setBusy(false);onBusy(false)}
  }
  const prepare=async()=>{
    if(busy||disabled)return
    clear();setBusy(true);onBusy(true)
    try{setPreview(await api(threadId,'/preview',{request}));setOperationId(crypto.randomUUID())}
    catch(e){setError(String(e))}finally{setBusy(false);onBusy(false)}
  }
  const execute=async()=>{
    if(!preview||!reviewed||busy||disabled)return
    setBusy(true);onBusy(true);setError('')
    try{
      const result=await api(threadId,'',{request,operation_id:operationId,digest:preview.digest,reviewed:true})
      setPreview(null);setReviewed(false);await refresh();await onChanged(result.thread_id)
    }catch(e){setError(`${String(e)} · 操作记录 ${operationId}。先刷新核对结果。`);setPreview(null);setReviewed(false);await refresh().catch(()=>{})}
    finally{setBusy(false);onBusy(false)}
  }
  return <details open={embedded || undefined} className="session-workflows" onToggle={event=>{if(event.currentTarget.open)void refresh().catch(e=>setError(String(e)))}}>
    <summary>会话分叉、回退与工作目录</summary>
    <p>回退只改变后续上下文。原始运行与证据仍可查看，文件及外部操作保持现状。</p>
    <label>会话标题 <input aria-label="新会话标题" value={title} disabled={busy||disabled||locked} onChange={event=>setTitle(event.target.value)} maxLength={80}/></label>
    <button disabled={busy||disabled||locked||!title.trim()} onClick={()=>void rename()}>保存会话标题</button>
    <label><input type="checkbox" aria-label="确认压缩会话上下文" disabled={busy||disabled||locked} checked={compactReviewed} onChange={event=>setCompactReviewed(event.target.checked)}/>压缩会调用当前模型并消耗本次任务预算；保留原始证据，结果未确认时禁止重放。</label>
    <button disabled={busy||disabled||locked||!compactReviewed} onClick={()=>{setCompactReviewed(false);void onCompact()}}>压缩会话上下文</button>
    <label>操作 <select aria-label="会话开发操作" value={action} disabled={busy||disabled||locked} onChange={event=>{const next=event.target.value as Action;setAction(next);setTarget(next==='handoff'?(isolation==='shared'?'worktree':'shared'):isolation);setBefore('');clear()}}>
      <option value="fork">分叉为新聊天</option><option value="revert">回退当前聊天上下文</option><option value="handoff">切换聊天工作目录</option>
    </select></label>
    {action!=='handoff'?<label>历史边界 <select aria-label="会话历史边界" value={before} disabled={busy||disabled||locked} onChange={event=>{setBefore(event.target.value);clear()}}>
      <option value="">{action==='revert'?'请选择回退前的运行':'保留全部上下文'}</option>
      {state?.checkpoints.map(item=><option key={item.run_id} value={item.run_id}>在“{item.prompt}”之前 · {item.created_at}</option>)}
    </select></label>:null}
    {action!=='revert'?<label>目标目录 <select aria-label="会话目标目录" value={target} disabled={busy||disabled||locked} onChange={event=>{setTarget(event.target.value as Isolation);clear()}}>
      <option value="shared">当前项目目录</option><option value="worktree">托管独立 worktree</option>
    </select></label>:null}
    {action==='handoff'?<label><input type="checkbox" aria-label="转移未提交修改" checked={transferChanges} disabled={busy||disabled||locked} onChange={e=>{setTransferChanges(e.target.checked);clear()}}/>转移暂存与未提交修改，成功后清理原位置中的已转移改动</label>:null}
    <button disabled={busy||disabled||locked||(action==='revert'&&!before)||(action==='handoff'&&target===isolation)} onClick={()=>void prepare()}>预览会话操作</button>
    {preview?<div className="workflow-preview" aria-label="会话操作预览">
      <p>来源：{preview.from}</p><p>目标：{request.isolation==='worktree'&&action!=='revert'?'新的独立 worktree':action==='revert'?preview.from:preview.project_source}</p>
      <p>保留 {preview.retained_runs} / {preview.visible_runs} 轮运行的上下文。{preview.history_effect}</p>
      {preview.git?.base?<p>已确认提交：{preview.git.base} {preview.git.source_dirty||preview.git.execution_dirty?action==='handoff'&&transferChanges?'· 预览包含整个仓库的暂存与未提交修改，成功后转移到目标':'· 源目录有未提交修改，保留在原处':''}</p>:null}
      <p>{preview.file_effect}</p>
      <label><input aria-label="确认会话操作影响" type="checkbox" disabled={busy||disabled} checked={reviewed} onChange={event=>setReviewed(event.target.checked)}/>已核对上下文边界、目标目录和文件影响</label>
      <button disabled={!reviewed||busy||disabled} onClick={()=>void execute()}>确认执行会话操作</button>
    </div>:null}
    {state?.operations.length?<div aria-label="会话操作记录">{state.operations.map(op=><div key={op.id}><p>{op.id} · {op.status==='completed'?'已完成':'结果未确认，禁止重放'} {op.status==='completed'&&op.result?.thread_id!==threadId?<button disabled={busy||disabled} onClick={()=>void onChanged(op.result!.thread_id)}>打开结果聊天</button>:null}</p>{op.status!=='completed'?<p>{op.error} {op.worktree?.root?`保留目录：${op.worktree.root}`:''} {op.native_result?.id?`保留分叉：${op.native_result.id}`:''}</p>:null}</div>)}</div>:null}
    <button disabled={busy} onClick={()=>void refresh().catch(e=>setError(String(e)))}>刷新操作记录</button>
    {error?<p role="alert">{error}</p>:null}
  </details>
}
