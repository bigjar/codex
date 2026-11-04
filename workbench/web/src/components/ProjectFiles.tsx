import { useEffect, useState } from 'react'
import type {PermissionPreset} from '../lib/project-permissions'
export type Project = {description?: string; pinned?: boolean; section?: string; archived_count?: number; id: string; name: string; path: string; closed: boolean; available: boolean;folders?:{id:string;path:string}[];primary_folder_id?:string;projectless?:boolean;permission_preset?:PermissionPreset}
export async function projectApi(path: string, init?: RequestInit) {
  const response = await fetch('/api/runtime/projects' + path, init)
  const value = await response.json()
  if (!response.ok) throw new Error(value.detail || '项目操作失败')
  return value
}
export function OpenProject({onOpen, onClose}: {onOpen: (project: Project) => void; onClose: () => void}) {
  const [path, setPath] = useState(''); const [error, setError] = useState(''); const [busy, setBusy] = useState(false)
  const [additional,setAdditional]=useState(''),[reviewed,setReviewed]=useState(false)
  async function open() {
    setBusy(true); setError('')
    try {const extra=additional.split('\n').map(s=>s.trim()).filter(Boolean);onOpen(await projectApi('', {method: 'POST', headers: {'Content-Type':'application/json'}, body: JSON.stringify({path,...(extra.length?{folders:[{path},...extra.map(path=>({path}))],reviewed}: {})})}))}
    catch(e) {setError(String(e))} finally {setBusy(false)}
  }
  return <div className="project-overlay"><section role="dialog" aria-modal="true" aria-label="打开项目文件夹" className="project-dialog">
    <h2>打开项目文件夹</h2><p>选择当前 Mac 上的文件夹，已有项目和普通文件夹均可。</p>
    <label>文件夹绝对路径<input autoFocus value={path} placeholder="/Users/你的名字/code/project" onChange={e=>{setPath(e.target.value);setReviewed(false)}} onKeyDown={e=>{if(e.key==='Enter' && !busy && path.trim()) void open()}} /></label>
    <button disabled={busy} onClick={async()=>{setBusy(true);setError('');try{if(window.workbenchDesktop){const selected=await window.workbenchDesktop.pickDirectory();if(selected){setPath(selected);setReviewed(false)}}else{const v=await projectApi('/pick',{method:'POST'});if(v.path){setPath(v.path);setReviewed(false)}}}catch(e){setError(String(e))}finally{setBusy(false)}}}>选择文件夹…</button>
    <details><summary>添加更多目录</summary><label>附加目录（每行一个绝对路径）<textarea aria-label="附加项目目录" value={additional} onChange={event=>{setAdditional(event.target.value);setReviewed(false)}}/></label><p>主目录用于配置和 Git 工作树。附加目录可读写、检索，所有工作树共享这些附加目录。</p><label><input type="checkbox" checked={reviewed} onChange={event=>setReviewed(event.target.checked)}/>已核对以上目录并允许项目读取和修改</label></details>
    {error ? <p role="alert">{error}</p> : null}<div className="project-actions"><button disabled={busy} onClick={onClose}>取消</button><button disabled={busy || !path.trim() || Boolean(additional.trim()&&!reviewed)} onClick={()=>void open()}>{busy?'处理中…':'打开项目'}</button></div>
  </section></div>
}
export function ProjectFiles({project, threadId, onReference, disabled}: {project: Project; threadId: string | null; onReference: (path: string) => void; disabled: boolean}) {
  const [path, setPath] = useState('.'); const [data, setData] = useState<{entries?: {name:string;path:string;directory:boolean}[];content?:string;limited?:boolean;truncated?:boolean} | null>(null)
  const [error, setError] = useState('')
  useEffect(()=>{let active=true;setData(null);setError('');projectApi('/'+project.id+'/files?'+new URLSearchParams({path,...(threadId?{thread_id:threadId}:{})})).then(v=>{if(active)setData(v)}).catch(e=>{if(active)setError(String(e))});return()=>{active=false}},[project.id,threadId,path])
  const parent = /^@root\/[^/]+\/?$/.test(path) ? '.' : path.includes('/') ? path.slice(0,path.lastIndexOf('/')) : '.'
  return <section className="project-files"><div className="project-actions"><button disabled={path==='.'} onClick={()=>setPath(parent)}>上一级</button><strong>{path}</strong>{data?.content!==undefined?<button disabled={disabled} onClick={()=>onReference(path)}>引用到提问</button>:null}</div>
    {error ? <p role="alert">{error}</p> : null}{!data&&!error?<p>加载文件…</p>:null}
    {data?.entries?.map(item=><button className="project-file-row" key={item.path} onClick={()=>setPath(item.path)}>{item.directory?'📁':'📄'} {item.name}</button>)}
    {data?.entries?.length===0?<p>此目录没有可显示的文件</p>:null}
    {data?.content!==undefined?<pre>{data.content}</pre>:null}{data?.limited||data?.truncated?<p>内容较多，仅展示前一部分。</p>:null}
  </section>
}

export function ProjectDirectories({project,onChanged,disabled=false,embedded=false}:{project:Project;onChanged:(primaryChanged?:boolean)=>void|Promise<void>;disabled?:boolean;embedded?:boolean}){
 const initial=()=>project.folders?.map(f=>f.path)||[project.path]
 const [paths,setPaths]=useState(initial),[primary,setPrimary]=useState(project.path),[extra,setExtra]=useState(''),[reviewed,setReviewed]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState(''),[message,setMessage]=useState('')
 useEffect(()=>{setPaths(initial());setPrimary(project.path);setReviewed(false);setMessage('')},[project.id,project.path,JSON.stringify(project.folders)])
 if(project.projectless)return null
 async function save(){setBusy(true);setError('');try{await projectApi('/'+encodeURIComponent(project.id),{method:'PATCH',headers:{'content-type':'application/json'},body:JSON.stringify({folders:paths.map(path=>({path})),primary_path:primary,reviewed})});setReviewed(false);setMessage('目录已保存；更换主目录后请新建聊天。');await onChanged(primary!==project.path)}catch(error){setError(String(error))}finally{setBusy(false)}}
 return <details open={embedded || undefined} className="project-directory-settings"><summary>项目目录</summary><p>主目录提供 AGENTS、技能、环境和 Git；附加目录仅提供文件读写和检索，所有工作树共享附加目录。</p>{paths.map(path=><div className="project-directory-row" key={path}><label><input type="radio" name={'primary-'+project.id} checked={primary===path} disabled={busy||disabled} onChange={()=>{setPrimary(path);setReviewed(false)}}/>主目录</label><code>{path}</code><button disabled={busy||disabled||paths.length===1} onClick={()=>{setPaths(values=>values.filter(v=>v!==path));if(primary===path)setPrimary(paths.find(v=>v!==path)||'');setReviewed(false)}}>移除</button></div>)}<div><input aria-label="新增项目目录" value={extra} onChange={event=>setExtra(event.target.value)} placeholder="附加目录绝对路径"/><button disabled={busy||disabled||!extra.trim()||paths.includes(extra.trim())||paths.length>=12} onClick={()=>{setPaths(values=>[...values,extra.trim()]);setExtra('');setReviewed(false)}}>添加目录</button><button disabled={busy||disabled||paths.length>=12} onClick={async()=>{try{const path=window.workbenchDesktop?await window.workbenchDesktop.pickDirectory():(await projectApi('/pick',{method:'POST'})).path;if(path&&!paths.includes(path)){setPaths(values=>[...values,path]);setReviewed(false)}}catch(error){setError(String(error))}}}>选择目录…</button></div><label><input type="checkbox" checked={reviewed} onChange={event=>setReviewed(event.target.checked)}/>已核对目录和项目读写范围</label><button disabled={!reviewed||busy||disabled} onClick={()=>void save()}>{busy?'正在保存…':'保存项目目录'}</button>{error?<p role="alert">{error}</p>:null}{message?<p role="status">{message}</p>:null}</details>
}
