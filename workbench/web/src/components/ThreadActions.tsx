import {useEffect,useRef,useState} from 'react'
import {DialogSurface} from './InteractionSurface'
import {ThreadMenuSurface,type ThreadMenuItem,type ThreadMenuRequest} from './ThreadMenuSurface'
import type {Project} from './ProjectFiles'
import type {Thread,ThreadDetail} from '../types'
import type {SidebarPreferences} from '../lib/sidebar'
import {devApi} from '../lib/developer'
import {flushDrafts} from '../lib/drafts'
import './ThreadActions.css'

type ReadState={firstUnread:{type:string;turnId?:string}|null;revision:string}
type ReadResult={available:boolean;read_state:ReadState|null;reason?:string|null}
type Listing={root:string;project_fingerprint:string}
type Editors={launch_epoch:string;preferences:{handlers:{id:string;label:string}[]};identities:Record<string,unknown>}
type Context={thread:Thread;detail:ThreadDetail;read:ReadResult;listing:Listing|null;editors:Editors|null;forkable:boolean;git:boolean;locked:boolean;sections:string[]}
type Preview={digest:string;file_effect?:string;history_effect?:string;child_threads?:number;shared_history_runs?:number}
type Dialog={kind:'rename'|'section'|'fork'|'delete'|'project';context:Context;preview?:Preview;isolation?:'shared'|'worktree';operationId?:string;projectId?:string;projectName?:string}
type LaunchRecovery={kind:'editor'|'workspace';threadId:string;operationId:string;cache:string;label:string;status?:string}
type Props={threads:Thread[];projects:Project[];preferences:SidebarPreferences;activeId:string|null;busy:boolean;onPreferences:(patch:Partial<SidebarPreferences>)=>Promise<void>;onRefreshPreferences:()=>Promise<void>;onChanged:()=>Promise<void>;onSelect:(id:string)=>void;onRemoved:(id:string)=>void}

async function api<T=Record<string,unknown>>(id:string,path='',body?:unknown,method=body===undefined?'GET':'POST',signal?:AbortSignal):Promise<T>{
 const response=await fetch(`/api/threads/${encodeURIComponent(id)}${path}`,{method,signal,headers:body===undefined?undefined:{'content-type':'application/json'},body:body===undefined?undefined:JSON.stringify(body)})
 const value=await response.json();if(!response.ok)throw Error(value.detail||'聊天操作失败');return value
}
export async function markThreadOpened(id:string){
 const result=await api<ReadResult>(id,'/read-state')
 if(result.available&&result.read_state?.firstUnread)await api(id,'/read-state',{operation:'read',expected_revision:result.read_state.revision,operation_id:crypto.randomUUID()})
}
export const projectPermissionResetPrefix='nexus:project-permission-reset:'
const projectPolicyResets=new Set<string>()
function rememberProjectPermissionReset(id:string,operation:string){
 projectPolicyResets.add(id)
 try{localStorage.setItem(projectPermissionResetPrefix+id,operation)}catch{}
}
export function consumeProjectPermissionReset(id:string){
 const key=projectPermissionResetPrefix+id
 let pending=projectPolicyResets.delete(id)
 try{pending=!!localStorage.getItem(key)||pending;if(pending)localStorage.removeItem(key)}catch{}
 return pending
}
export function conversationMarkdown(detail:ThreadDetail){
 return detail.messages.filter(message=>message.role==='user'||message.role==='assistant').map(message=>`## ${message.role==='user'?'用户':'助手'}\n\n${message.content}`).join('\n\n---\n\n')
}
const separator=(id:string):ThreadMenuItem=>({id,label:'',type:'separator'})

/** One target snapshot per explicit action, shared by row menus and shortcuts. */
export function useThreadActions(props:Props){
 const latest=useRef(props);latest.current=props
 const epoch=useRef(0),pending=useRef<AbortController|null>(null),context=useRef<Context|null>(null),input=useRef<HTMLInputElement>(null),inFlight=useRef(false)
 const [request,setRequest]=useState<ThreadMenuRequest|null>(null),[dialog,setDialog]=useState<Dialog|null>(null),[name,setName]=useState(''),[working,setWorking]=useState(false),[notice,setNotice]=useState(''),[error,setError]=useState('')
 const [recovery,setRecovery]=useState<LaunchRecovery|null>(null)
 const close=()=>{epoch.current++;pending.current?.abort();setRequest(null);setNotice('')}
 useEffect(()=>()=>{epoch.current++;pending.current?.abort()},[])
 useEffect(()=>{if(dialog?.kind==='rename'||dialog?.kind==='section')requestAnimationFrame(()=>{input.current?.focus();input.current?.select()})},[dialog?.kind])
 const perform=async(work:()=>Promise<void>)=>{if(inFlight.current)return;inFlight.current=true;setWorking(true);setError('');setNotice('');try{await work()}catch(error){setError(String(error))}finally{inFlight.current=false;setWorking(false)}}
 const patch=async(ctx:Context,body:Record<string,unknown>)=>{
  const response=await fetch('/api/runtime/threads/'+encodeURIComponent(ctx.thread.id),{method:'PATCH',headers:{'content-type':'application/json'},body:JSON.stringify({...body,operation_id:crypto.randomUUID()})});const value=await response.json();if(!response.ok)throw Error(value.detail||'聊天操作失败');await latest.current.onChanged()
 }
 const section=async(ctx:Context,value:string,created=false)=>{
  if(created&&(value==='项目'||ctx.sections.includes(value)))throw Error(value==='项目'?'“项目”是保留名称，请使用其他分区名称':'分区名称已存在')
  if(value&&ctx.thread.pinned)await patch(ctx,{pinned:false})
  const prefs=latest.current.preferences,next={...prefs.thread_sections};if(value)next[ctx.thread.id]=value;else delete next[ctx.thread.id]
  await latest.current.onPreferences({thread_sections:next,...(created?{sections:[...new Set([...prefs.sections,value])]}:{})});setNotice(value?`已移至“${value}”`:'已移出分区')
 }
 const prepare=async(thread:Thread):Promise<Context>=>{
  pending.current?.abort();const controller=new AbortController();pending.current=controller
  const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(12000)]),scope={projectId:thread.workspace_id||'default',threadId:thread.id}
  const detail=await api<ThreadDetail>(thread.id,'',undefined,'GET',signal)
  const abortable=<T,>(promise:Promise<T>|undefined)=>new Promise<T|undefined>((resolve,reject)=>{if(signal.aborted){reject(signal.reason);return};const abort=()=>reject(signal.reason);signal.addEventListener('abort',abort,{once:true});Promise.resolve(promise).then(resolve,reject).finally(()=>signal.removeEventListener('abort',abort))})
  // Opening a menu uses the observed read revision from the detail snapshot.
  // The mutation still checks that exact revision against the native store.
  const read:ReadResult={available:!!detail.thread.read_state,read_state:detail.thread.read_state??null}
  const [listing,editors,workflow,git]=await Promise.allSettled([
   devApi(scope,'files',{signal},{path:'.'}) as Promise<Listing>,
   abortable(window.workbenchDesktop?.editors?.({action:'get'}) as Promise<Editors>|undefined),
   api<{checkpoints:unknown[];lock:{status:string}|null}>(thread.id,'/workflow',undefined,'GET',signal),
   devApi(scope,'git/summary',{signal}),
  ])
  if(signal.aborted)throw signal.reason
  const p=latest.current,sections=[...new Set([...p.preferences.sections,...p.projects.map(project=>project.section||''),...Object.values(p.preferences.thread_sections)].filter(value=>value&&value!=='项目'))]
  return{thread:{...thread,...detail.thread},detail,read,listing:listing.status==='fulfilled'&&typeof listing.value?.root==='string'?listing.value:null,editors:editors.status==='fulfilled'&&editors.value?.preferences?editors.value:null,forkable:workflow.status==='fulfilled'&&Array.isArray(workflow.value.checkpoints)&&workflow.value.checkpoints.length>0,locked:workflow.status==='fulfilled'&&!!workflow.value.lock&&workflow.value.lock.status!=='completed',git:git.status==='fulfilled',sections}
 }
 const select=async(id:string,ctx=context.current)=>{
  setRequest(null);if(!ctx||inFlight.current)return
  const thread=ctx.thread,p=latest.current,prefs=p.preferences
  if(id==='rename'){setName(thread.title);setDialog({kind:'rename',context:ctx});return}
  if(id==='new-section'){setName('');setDialog({kind:'section',context:ctx});return}
  await perform(async()=>{
   if(id==='pin'){await patch(ctx,{pinned:!thread.pinned});return}
   if(id==='read'){
    const read=ctx.read;if(!read.available||!read.read_state)throw Error(read.reason||'此聊天暂不支持读态更新')
    await api(thread.id,'/read-state',{operation:read.read_state.firstUnread?'read':'unread',expected_revision:read.read_state.revision,operation_id:crypto.randomUUID()});await p.onChanged();return
   }
   if(id==='project-remove'||id.startsWith('project:')){
    const target=id.slice(8),project=id==='project-remove'?'':p.projects.find(project=>project.id===target&&!project.closed&&!project.projectless&&project.available)?.id
    if(project===undefined)throw Error('项目列表已变化，请重新打开菜单')
    if(!project){await p.onPreferences({thread_projects:{...prefs.thread_projects,[thread.id]:''}});setNotice('已移出项目');return}
    await flushDrafts();const preview=await api<Preview>(thread.id,'/project/preview',{project_id:project});setDialog({kind:'project',context:ctx,preview,projectId:project,projectName:p.projects.find(p=>p.id===project)?.name,operationId:crypto.randomUUID()});return
   }
   if(id.startsWith('section:')){const value=ctx.sections[Number(id.slice(8))];if(value===undefined)throw Error('分区已变化，请重新打开菜单');await section(ctx,prefs.thread_sections[thread.id]===value?'':value);return}
   if(id==='fork-local'||id==='fork-worktree'){
    await flushDrafts()
    const isolation=id==='fork-local'?(ctx.detail.run_options?.isolation||'shared'):'worktree',preview=await api<Preview>(thread.id,'/workflow/preview',{request:{action:'fork',isolation,before_run_id:null}})
    setDialog({kind:'fork',context:ctx,preview,isolation,operationId:crypto.randomUUID()});return
   }
   if(id==='copy-link'||id==='copy-id'||id==='copy-markdown'||id==='copy-cwd'){
    const text=id==='copy-link'?`nexus://threads/${encodeURIComponent(thread.id)}`:id==='copy-id'?thread.id:id==='copy-cwd'?ctx.listing?.root:conversationMarkdown(await api<ThreadDetail>(thread.id))
    if(!text)throw Error('没有可复制的内容');await navigator.clipboard.writeText(text);setNotice(id==='copy-markdown'?'已将对话复制为 Markdown':id==='copy-cwd'?'已复制工作目录':'已复制');return
   }
   if(id==='new-window'){
    if(window.workbenchDesktop?.openChatWindow)await window.workbenchDesktop.openChatWindow({threadId:thread.id,mode:'chat'})
    else{const url=new URL(location.href);url.search='';url.searchParams.set('thread',thread.id);const opened=window.open(url.href,'_blank');if(!opened)throw Error('新窗口被浏览器阻止，请允许弹出窗口');opened.opener=null};return
   }
   if(id.startsWith('editor:')){
    const handler=ctx.editors?.preferences.handlers.find(handler=>handler.id===id.slice(7)),listing=ctx.listing;if(!handler||!listing||!window.workbenchDesktop?.editors)throw Error('打开方式已变化，请重新打开菜单')
    const cache='nexus:thread-editor:'+thread.id+':'+handler.id,prior=localStorage.getItem(cache),operation_id=prior||crypto.randomUUID(),candidate:LaunchRecovery={kind:'editor',threadId:thread.id,operationId:operation_id,cache,label:handler.label}
    if(prior){setRecovery(candidate);throw Error('上一次编辑器打开结果尚未核对')};localStorage.setItem(cache,operation_id);setRecovery(candidate)
    const result=await window.workbenchDesktop.editors({action:'open',operation_id,project_id:thread.workspace_id||'default',thread_id:thread.id,path:'.',line:1,column:1,handler_id:handler.id,launch_epoch:ctx.editors!.launch_epoch,expected_root:listing.root,expected_project_fingerprint:listing.project_fingerprint})
    if(result.status==='unknown'||result.status==='starting'||result.status==='preparing')throw Error('编辑器启动结果未知，请在“设置 → 外部编辑器”核对；不会自动再次启动')
    localStorage.removeItem(cache);setRecovery(null);if(result.status==='failed')throw Error('编辑器启动失败');setNotice('已在'+handler.label+'中打开');return
   }
   if(id==='workspace:finder'||id==='workspace:terminal'){
    if(!ctx.listing||!window.workbenchDesktop?.openThreadWorkspace)throw Error('当前窗口无法打开工作目录')
    const cache='nexus:thread-workspace:'+thread.id,target=id==='workspace:finder'?'finder':'terminal',prior=localStorage.getItem(cache),operation_id=prior||crypto.randomUUID(),candidate:LaunchRecovery={kind:'workspace',threadId:thread.id,operationId:operation_id,cache,label:target==='finder'?'Finder':'终端'}
    if(prior){setRecovery(candidate);throw Error('上一次打开结果尚未核对，请先检查已有窗口')}
    localStorage.setItem(cache,operation_id);setRecovery(candidate)
    const result=await window.workbenchDesktop.openThreadWorkspace({project_id:thread.workspace_id||'default',thread_id:thread.id,expected_root:ctx.listing.root,expected_project_fingerprint:ctx.listing.project_fingerprint,target,operation_id})
    if(['unknown','starting','preparing'].includes(result.status))throw Error('打开结果未知，请先核对已有窗口；不会自动再次启动')
    localStorage.removeItem(cache);setRecovery(null);if(result.status==='failed')throw Error('无法打开工作目录');return
   }
   if(id==='archive'){await patch(ctx,{archived:!thread.archived});if(!thread.archived)p.onRemoved(thread.id);return}
   if(id==='delete'){const operationId=localStorage.getItem('nexus:thread-delete:'+thread.id);if(operationId){setDialog({kind:'delete',context:ctx,operationId});return};await flushDrafts();const preview=await api<Preview>(thread.id,'/delete/preview',{});setDialog({kind:'delete',context:ctx,preview});return}
  })
 }
 const items=(ctx:Context):ThreadMenuItem[]=>{
  const thread=ctx.thread,p=latest.current,blocked=p.busy||!!thread.active_run||ctx.locked,assignment=p.preferences.thread_projects?.[thread.id]??thread.workspace_id??'default',sections=ctx.sections
  const projectItems:ThreadMenuItem[]=p.projects.filter(project=>!project.closed&&!project.projectless&&project.available&&project.id!==assignment).map(project=>({id:`project:${project.id}`,label:project.name,enabled:!blocked,icon:'folder'}))
  if(assignment)projectItems.push(...(projectItems.length?[separator('project-separator')]:[]),{id:'project-remove',label:'从项目中移除',enabled:!blocked})
  const targets:ThreadMenuItem[]=[...(window.workbenchDesktop?.openThreadWorkspace?[{id:'workspace:finder',label:'Finder',icon:'folder' as const},{id:'workspace:terminal',label:'终端',icon:'open' as const}]:[]),...(ctx.editors?.preferences.handlers.map(handler=>({id:`editor:${handler.id}`,label:handler.label,enabled:!!ctx.editors?.identities?.[handler.id]}))||[])]
  return[
   {id:'rename',label:'重命名',icon:'pencil',accelerator:'Alt+CmdOrCtrl+R',enabled:!blocked},
   {id:'pin',label:thread.pinned?'取消置顶':'置顶',icon:thread.pinned?'unpin':'pin',accelerator:'Alt+CmdOrCtrl+P',enabled:!blocked},
   {id:'read',label:ctx.read.read_state?.firstUnread?'标记为已读':'标记为未读',icon:'eye',accelerator:'Shift+CmdOrCtrl+U',enabled:ctx.read.available},
   {id:'project',label:'项目',icon:'folder',enabled:projectItems.length>0&&!blocked,submenu:projectItems.length?projectItems:undefined},
   {id:'section',label:'分区',icon:'list',enabled:!blocked,submenu:[...sections.map((label,index):ThreadMenuItem=>({id:`section:${index}`,label,type:'checkbox',checked:p.preferences.thread_sections[thread.id]===label})),...(sections.length?[separator('section-separator')]:[]),{id:'new-section',label:'新建分区…',icon:'new'}]},
   separator('continuation-separator'),
   {id:'fork',label:'分叉',icon:'branch',enabled:!blocked&&ctx.forkable,submenu:[{id:'fork-local',label:ctx.detail.run_options?.isolation==='worktree'?'在同一工作树中创建聊天分支':'创建聊天分支',enabled:!blocked&&ctx.forkable},{id:'fork-worktree',label:'在新工作树中创建聊天分支',enabled:!blocked&&ctx.forkable&&ctx.git}]},
   separator('copy-separator'),
   {id:'copy',label:'复制',icon:'copy',submenu:[{id:'copy-link',label:'复制深度链接'},{id:'copy-markdown',label:'复制为 Markdown'},{id:'copy-cwd',label:'复制工作目录',enabled:!!ctx.listing}]},
   separator('window-separator'),
   {id:'new-window',label:'在新窗口中打开',icon:'window'},
   {id:'open-in',label:'打开方式',icon:'open',enabled:!!ctx.listing&&targets.length>0,submenu:targets.length?targets:[{id:'open-unavailable',label:'未发现可用应用',enabled:false}]},
   separator('lifecycle-separator'),
   {id:'archive',label:thread.archived?'取消归档':'归档',icon:'archive',accelerator:'Shift+CmdOrCtrl+A',enabled:!blocked},
   {id:'delete',label:localStorage.getItem('nexus:thread-delete:'+thread.id)?'核对删除状态':'永久删除',icon:'trash',enabled:!!localStorage.getItem('nexus:thread-delete:'+thread.id)||!blocked},
  ]
 }
 const open=async(thread:Thread,x:number,y:number,returnFocus:HTMLElement,direct?:string)=>{
  if(inFlight.current)return
  const token=++epoch.current;setRequest(null);setError('');setNotice('正在准备聊天菜单…')
  const listeners=new AbortController()
  const cancel=()=>{if(epoch.current===token){epoch.current++;pending.current?.abort();setNotice('')};listeners.abort()}
  const key=(event:KeyboardEvent)=>{if(event.key==='Escape')cancel()}
  const options={capture:true,signal:listeners.signal};document.addEventListener('pointerdown',cancel,options);document.addEventListener('contextmenu',cancel,options);document.addEventListener('keydown',key,options)
  try{const prepared=prepare(thread);pending.current?.signal.addEventListener('abort',()=>listeners.abort(),{once:true});const ctx=await prepared;if(token!==epoch.current)return;context.current=ctx;setNotice('');if(direct){const action=items(ctx).find(action=>action.id===direct);if(action?.enabled!==false)await select(direct,ctx)}else setRequest({items:items(ctx),x,y,returnFocus,token})}catch(error){if(token===epoch.current){setNotice('');setError(String(error))}}finally{listeners.abort()}
 }
 useEffect(()=>{
  const key=(event:KeyboardEvent)=>{
   if(event.defaultPrevented||event.repeat||document.querySelector('dialog[open]')||!(event.metaKey||event.ctrlKey)||!document.querySelector('.workspace-thread-title')?.getClientRects().length)return
   const letter=event.code.startsWith('Key')?event.code.slice(3).toLowerCase():event.key.toLowerCase()
   const action=event.altKey&&!event.shiftKey?(letter==='r'?'rename':letter==='p'?'pin':null):event.shiftKey&&!event.altKey?(letter==='u'?'read':letter==='a'?'archive':null):null
   if(!action)return
   const p=latest.current,element=event.target instanceof HTMLElement?event.target:null,id=request?context.current?.thread.id:element?.closest<HTMLElement>('[data-thread-id]')?.dataset.threadId||p.activeId,thread=p.threads.find(thread=>thread.id===id)
   if(!thread||p.busy)return;event.preventDefault();event.stopPropagation();if(request&&context.current){const entry=items(context.current).find(item=>item.id===action);if(entry?.enabled!==false)void select(action,context.current)}else void open(thread,0,0,element||document.body,action)
  };document.addEventListener('keydown',key);return()=>document.removeEventListener('keydown',key)
 })
 const confirm=()=>{if(!dialog)return;const current=dialog;void perform(async()=>{
  const id=current.context.thread.id
  if(current.kind==='rename'){await patch(current.context,{title:name.trim()});setDialog(null)}
  else if(current.kind==='section'){await section(current.context,name.trim(),true);setDialog(null)}
  else if(current.kind==='fork'){
   await flushDrafts()
   const result=await api<{thread_id:string}>(id,'/workflow',{request:{action:'fork',isolation:current.isolation,before_run_id:null},operation_id:current.operationId,digest:current.preview!.digest,reviewed:true});await latest.current.onChanged();setDialog(null);latest.current.onSelect(result.thread_id)
  }else if(current.kind==='project'){
   await flushDrafts()
   await api(id,'/project',{project_id:current.projectId,digest:current.preview!.digest,reviewed:true,operation_id:current.operationId});rememberProjectPermissionReset(id,current.operationId!);await latest.current.onChanged();await latest.current.onRefreshPreferences();setDialog(null);if(latest.current.activeId===id)latest.current.onSelect(id);setNotice('已移至“'+current.projectName+'”')
  }else{
   if(current.operationId)return
   await flushDrafts()
   const operationId=crypto.randomUUID();localStorage.setItem('nexus:thread-delete:'+id,operationId);setDialog({...current,operationId})
   const result=await api<{deleted?:boolean;status?:string}>(id,'',{operation_id:operationId,digest:current.preview!.digest,reviewed:true},'DELETE')
   if(result.status==='unknown')throw Error('删除结果未知，请核对操作状态；不会自动重试')
   localStorage.removeItem('nexus:thread-delete:'+id);await latest.current.onChanged();latest.current.onRemoved(id);setDialog(null);setNotice('聊天已删除')
  }
 })}
 const title=dialog?.kind==='rename'?'重命名聊天':dialog?.kind==='section'?'新建分区':dialog?.kind==='fork'?'创建聊天分支':dialog?.kind==='project'?'移动到项目':'要删除聊天吗？'
 const surface=<>
  <ThreadMenuSurface request={request} onSelect={id=>void select(id)} onClose={close}/>
  {(notice||error)&&!dialog&&!recovery?<div className={'thread-menu-notice '+(error?'thread-menu-notice--error':'')} role={error?'alert':'status'}><span>{error||notice}</span><button aria-label="关闭聊天操作提示" onClick={()=>{setNotice('');setError('')}}>×</button></div>:null}
  <DialogSurface open={!!dialog} title={title} busy={working} onClose={()=>setDialog(null)} className="thread-action-dialog">
   {dialog?.kind==='rename'||dialog?.kind==='section'?<label>{dialog.kind==='rename'?'聊天名称':'分区名称'}<input ref={input} aria-label={dialog.kind==='rename'?'聊天名称':'分区名称'} value={name} maxLength={dialog.kind==='rename'?80:60} disabled={working} onChange={event=>setName(event.target.value)} onKeyDown={event=>{if(event.key==='Enter'&&!event.nativeEvent.isComposing&&name.trim()){event.preventDefault();confirm()}}}/></label>:null}
   {dialog?.kind==='delete'?<><p>此操作将永久删除该聊天及其子智能体聊天，且无法撤销。</p><strong>{dialog.context.thread.title}</strong><p className="thread-action-detail">项目中的文件将保留。独立创建的聊天分支不会被删除。</p></>:null}
   {dialog?.kind==='fork'?<><p>将复制“{dialog.context.thread.title}”的对话，创建{dialog.isolation==='worktree'?'位于独立工作树的':'同一目录中的'}聊天分支。</p><p className="thread-action-detail">原聊天保留。{dialog.preview?.file_effect}</p></>:null}
   {dialog?.kind==='project'?<><p>将“{dialog.context.thread.title}”移至“{dialog.projectName}”。后续任务将在目标项目的目录中执行。</p><p className="thread-action-detail">现有文件与历史记录保留。{dialog.preview?.file_effect}</p></>:null}
   {error?<p role="alert">{error}</p>:null}
   {dialog?.kind==='delete'&&dialog.operationId?<button disabled={working} onClick={()=>void perform(async()=>{const {operation:result}=await api<{operation:{status:string}}>(dialog.context.thread.id,'/delete/operations/'+dialog.operationId);if(result.status==='completed'){localStorage.removeItem('nexus:thread-delete:'+dialog.context.thread.id);await latest.current.onChanged();latest.current.onRemoved(dialog.context.thread.id);setDialog(null)}else if(result.status==='failed'){localStorage.removeItem('nexus:thread-delete:'+dialog.context.thread.id);setDialog({...dialog,operationId:undefined,preview:await api<Preview>(dialog.context.thread.id,'/delete/preview',{})});setNotice('上次删除未执行，请重新核对预览')}else setError(result.status==='unknown'?'删除结果未知，请先核对；此操作不会被自动重放':`操作状态：${result.status}`)})}>核对操作状态</button>:null}
   <footer><button disabled={working} onClick={()=>setDialog(null)}>取消</button><button className={dialog?.kind==='delete'?'thread-delete-confirm':'thread-action-confirm'} disabled={working||((dialog?.kind==='rename'||dialog?.kind==='section')&&!name.trim())||(dialog?.kind==='delete'&&!!dialog.operationId)} onClick={confirm}>{working?'处理中…':dialog?.kind==='delete'?'删除':dialog?.kind==='fork'?'创建分支':dialog?.kind==='section'?'创建':dialog?.kind==='project'?'移动':'保存'}</button></footer>
  </DialogSurface>
  <DialogSurface open={!!recovery&&!working} title="核对打开状态" busy={working} onClose={()=>setRecovery(null)} className="thread-action-dialog">
   <p>已请求在{recovery?.label}中打开工作目录。结果未确认时不会再次启动。</p>
   {recovery?.status==='unknown'?<p>请检查已有窗口，确认后再允许新的打开操作。</p>:null}
   {error?<p role="alert">{error}</p>:null}
   <footer><button disabled={working} onClick={()=>setRecovery(null)}>关闭</button><button disabled={working} onClick={()=>void perform(async()=>{
    if(!recovery)return
    const bridge=recovery.kind==='workspace'?window.workbenchDesktop?.threadWorkspaceOperation:window.workbenchDesktop?.editors;if(!bridge)throw Error('此窗口无法核对打开状态')
    if(recovery.status==='unknown'){await bridge({action:'resolve',operation_id:recovery.operationId,reviewed:true});localStorage.removeItem(recovery.cache);setRecovery(null);setNotice('已核对，可以重新选择打开方式');return}
    const result=await bridge({action:'inspect',operation_id:recovery.operationId});if(['preparing','starting'].includes(result.status)){setNotice('仍在准备打开，请稍后再核对');return}
    if(result.status==='unknown'){setRecovery({...recovery,status:'unknown'});return}
    localStorage.removeItem(recovery.cache);setRecovery(null);setNotice(result.status==='not_found'?'未产生打开操作，可以重新选择打开方式':'打开记录已核对')
   })}>{recovery?.status==='unknown'?'已人工核对已有窗口':'核对状态'}</button></footer>
  </DialogSurface>
 </>
 return{open,close,surface,targetId:request?context.current?.thread.id:null}
}
