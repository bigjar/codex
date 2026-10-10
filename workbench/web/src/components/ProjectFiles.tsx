import { useEffect, useState } from 'react'
export type Project = {description?: string; pinned?: boolean; section?: string; archived_count?: number; id: string; name: string; path: string; closed: boolean; available: boolean}
export async function projectApi(path: string, init?: RequestInit) {
  const response = await fetch('/api/runtime/projects' + path, init)
  const value = await response.json()
  if (!response.ok) throw new Error(value.detail || '项目操作失败')
  return value
}
export function OpenProject({onOpen, onClose}: {onOpen: (project: Project) => void; onClose: () => void}) {
  const [path, setPath] = useState(''); const [error, setError] = useState(''); const [busy, setBusy] = useState(false)
  async function open() {
    setBusy(true); setError('')
    try {onOpen(await projectApi('', {method: 'POST', headers: {'Content-Type':'application/json'}, body: JSON.stringify({path})}))}
    catch(e) {setError(String(e))} finally {setBusy(false)}
  }
  return <div className="project-overlay"><section role="dialog" aria-modal="true" aria-label="打开项目文件夹" className="project-dialog">
    <h2>打开项目文件夹</h2><p>选择当前 Mac 上的文件夹，已有项目和普通文件夹均可。</p>
    <label>文件夹绝对路径<input autoFocus value={path} placeholder="/Users/你的名字/code/project" onChange={e=>setPath(e.target.value)} onKeyDown={e=>{if(e.key==='Enter' && !busy && path.trim()) void open()}} /></label>
    <button disabled={busy} onClick={async()=>{setBusy(true);setError('');try{const v=await projectApi('/pick',{method:'POST'});if(v.path)setPath(v.path)}catch(e){setError(String(e))}finally{setBusy(false)}}}>选择文件夹…</button>
    {error ? <p role="alert">{error}</p> : null}<div className="project-actions"><button disabled={busy} onClick={onClose}>取消</button><button disabled={busy || !path.trim()} onClick={()=>void open()}>{busy?'处理中…':'打开项目'}</button></div>
  </section></div>
}
export function ProjectFiles({project, threadId, onReference, disabled}: {project: Project; threadId: string | null; onReference: (path: string) => void; disabled: boolean}) {
  const [path, setPath] = useState('.'); const [data, setData] = useState<{entries?: {name:string;path:string;directory:boolean}[];content?:string;limited?:boolean;truncated?:boolean} | null>(null)
  const [error, setError] = useState('')
  useEffect(()=>{let active=true;setData(null);setError('');projectApi('/'+project.id+'/files?'+new URLSearchParams({path,...(threadId?{thread_id:threadId}:{})})).then(v=>{if(active)setData(v)}).catch(e=>{if(active)setError(String(e))});return()=>{active=false}},[project.id,threadId,path])
  const parent = path.includes('/') ? path.slice(0,path.lastIndexOf('/')) : '.'
  return <section className="project-files"><div className="project-actions"><button disabled={path==='.'} onClick={()=>setPath(parent)}>上一级</button><strong>{path}</strong>{data?.content!==undefined?<button disabled={disabled} onClick={()=>onReference(path)}>引用到提问</button>:null}</div>
    {error ? <p role="alert">{error}</p> : null}{!data&&!error?<p>加载文件…</p>:null}
    {data?.entries?.map(item=><button className="project-file-row" key={item.path} onClick={()=>setPath(item.path)}>{item.directory?'📁':'📄'} {item.name}</button>)}
    {data?.entries?.length===0?<p>此目录没有可显示的文件</p>:null}
    {data?.content!==undefined?<pre>{data.content}</pre>:null}{data?.limited||data?.truncated?<p>内容较多，仅展示前一部分。</p>:null}
  </section>
}
