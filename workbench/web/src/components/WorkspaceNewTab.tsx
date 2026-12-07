import {useRef,useState} from 'react'
import {ArrowLeft,ArrowRight,FileDiff,Folders,Globe,MoreHorizontal,Puzzle,RefreshCw,TerminalSquare} from 'lucide-react'
import {addressFromInput,browserSites} from '../lib/browser-launcher'
import {registry,type ToolKind} from '../lib/shell'
import './WorkspaceNewTab.css'

const tools=[
 {kind:'review',icon:FileDiff},
 {kind:'terminal',icon:TerminalSquare},
 {kind:'editor',icon:Folders},
] as const

export function WorkspaceNewTab({projectId,threadId,disabled,terminalDisabled,onTool,onMore,onNavigate}:{
 projectId:string
 threadId:string|null
 disabled:boolean
 terminalDisabled:boolean
 onTool:(kind:ToolKind)=>void
 onMore:(anchor:HTMLElement)=>void
 onNavigate:(url:string)=>Promise<void>
}){
 const [address,setAddress]=useState('')
 const [busy,setBusy]=useState(false)
 const [error,setError]=useState('')
 const addressInput=useRef<HTMLInputElement>(null)
 const sites=browserSites(projectId,threadId)
 async function navigate(value:string){
  if(disabled||busy||!value.trim())return
  setBusy(true)
  setError('')
  try{await onNavigate(addressFromInput(value))}
  catch(error){setError(error instanceof Error?error.message:String(error))}
  finally{setBusy(false)}
 }
 return <section className="workspace-new-tab" aria-label="新标签页">
  <div className="workspace-new-tab-toolbar">
   <div className="workspace-new-tab-history">
    <button type="button" aria-label="浏览器后退" disabled><ArrowLeft size={15}/></button>
    <button type="button" aria-label="浏览器前进" disabled><ArrowRight size={15}/></button>
    <button type="button" aria-label="重新加载新标签页" title="重新加载新标签页" disabled={busy} onClick={()=>{setAddress('');setError('');addressInput.current?.focus()}}><RefreshCw size={15}/></button>
   </div>
   <form onSubmit={event=>{event.preventDefault();void navigate(address)}}>
    <input ref={addressInput} aria-label="搜索或输入网址" placeholder="搜索或输入网址" type="text" autoComplete="off" spellCheck={false} value={address} disabled={disabled||busy} onChange={event=>setAddress(event.target.value)}/>
   </form>
   <div className="workspace-new-tab-actions">
    <button type="button" aria-label="插件 App" title="插件 App" disabled={busy} onClick={()=>onTool('apps')}><Puzzle size={15}/></button>
    <button type="button" aria-label="更多工具" title="更多工具" disabled={busy} onClick={event=>onMore(event.currentTarget)}><MoreHorizontal size={16}/></button>
   </div>
  </div>
  {busy?<p className="workspace-new-tab-status" role="status">正在打开网页…</p>:null}
  {error?<p className="workspace-new-tab-status" role="alert">{error}</p>:null}
  <div className="workspace-new-tab-body">
   <section aria-label="工具">
    <h2>工具</h2>
    <div className="workspace-new-tab-tools">
     {tools.map(({kind,icon:Icon})=><button type="button" key={kind} disabled={busy||(kind==='terminal'&&(terminalDisabled||disabled))} onClick={()=>onTool(kind)}><Icon size={16}/>{registry[kind].title}</button>)}
    </div>
   </section>
   {sites.length?<section aria-label="推荐">
    <h2>推荐</h2>
    <div className="workspace-new-tab-sites">
     {sites.map(site=><button type="button" key={site.url} title={site.url} disabled={disabled||busy} onClick={()=>void navigate(site.url)}><Globe size={26}/><span>{site.title}</span></button>)}
    </div>
   </section>:null}
  </div>
 </section>
}
