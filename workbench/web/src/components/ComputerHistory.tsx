import {useEffect,useRef,useState} from 'react'
import type {AttachmentRef} from '../lib/attachments'
import './ComputerHistory.css'

type Revision=string|number|null
type Scope={projectId:string;threadId:string|null}
type Application={app_id:string;name:string;browser:boolean;hosts:string[]}
type DraftApplication={app_id:string;name:string;browser:boolean;hostsText:string}
type Configuration={revision:Revision;enabled:boolean;paused:boolean;applications:Application[];last_error?:string|null}
type Status={configuration:Configuration;state:'off'|'paused'|'running';collector_active:boolean;helper_available:boolean;permissions:unknown;count:number;timeline_revision:Revision;timeline_epoch:string|number;retention_hours:number;event_limit:number;byte_limit:number;notice?:string}
type HistoryEvent={id:string;source_version:string|number;observed_at:string;received_at:string;app_id:string;name:string;trigger:string;url?:string;title:string;text:string;is_browser:boolean}
type Timeline={revision:Revision;epoch:string|number;events:HistoryEvent[];next_offset:number|null}
type Grant={revision:Revision;enabled:boolean;root:string;fingerprint:string}
type Inspection={accessibility:unknown;apps:Omit<Application,'hosts'>[]}
type ConfirmAction={kind:'start'|'pause'|'stop'|'clear'|'delete';ids?:string[];configurationRevision:Revision;timelineRevision:Revision}

async function api<T>(path='',body?:object,method=body?'POST':'GET',signal?:AbortSignal):Promise<T>{
 const response=await fetch('/api/computer-history'+path,{method,signal,...(body?{headers:{'Content-Type':'application/json'},body:JSON.stringify(body)}:{})})
 const value=await response.json();if(!response.ok)throw Error(value.detail||'Computer History 操作失败');return value as T
}
function statusValue(value:Status):Status{
 if(!value||!value.configuration||!Object.prototype.hasOwnProperty.call(value.configuration,'revision')||typeof value.configuration.enabled!=='boolean'||typeof value.configuration.paused!=='boolean'||!Array.isArray(value.configuration.applications)||value.configuration.applications.some(app=>!app||typeof app.app_id!=='string'||typeof app.name!=='string'||typeof app.browser!=='boolean'||!Array.isArray(app.hosts)||app.hosts.some(host=>typeof host!=='string'))||!['off','paused','running'].includes(value.state)||typeof value.collector_active!=='boolean'||typeof value.helper_available!=='boolean'||!Number.isFinite(value.count))throw Error('Computer History 状态格式无效')
 return value
}
const draftOf=(applications:Application[]):DraftApplication[]=>applications.map(app=>({app_id:app.app_id,name:app.name,browser:app.browser,hostsText:app.hosts.join('\n')}))
const hostNames=(value:string)=>[...new Set(value.split(/[\n,]/).map(host=>host.trim().replace(/\.+$/,'').toLowerCase()).filter(Boolean))]
function canonicalHost(value:string):boolean{try{return new URL('https://'+value).hostname===value}catch{return false}}
function applicationValues(drafts:DraftApplication[]):Application[]{
 const ids=new Set<string>();let totalHosts=0;return drafts.map((draft,index)=>{
  const app_id=draft.app_id.trim(),name=draft.name.trim(),hosts=draft.browser?hostNames(draft.hostsText):[]
  if(!/^[A-Za-z0-9][A-Za-z0-9._-]{0,239}$/.test(app_id)||!name||name.length>120||/[\u0000-\u001f\u007f]/.test(name)||ids.has(app_id))throw Error(`应用 ${index+1} 的标识或名称无效、重复`)
  ids.add(app_id)
  if(draft.browser&&!hosts.length)throw Error(`请为浏览器 ${name} 指定至少一个精确网站主机名`)
  if(hosts.length>32||hosts.some(host=>host.length>253||!host.split('.').every(label=>/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))||!canonicalHost(host)))throw Error(`浏览器 ${name} 的网站主机名无效：仅精确主机名，不含通配符、协议、端口、路径或查询`)
  totalHosts+=hosts.length;if(totalHosts>128)throw Error('所有应用的网站范围合计不能超过128个主机名')
  return{app_id,name,browser:draft.browser,hosts}
 })
}
function time(value:string){const date=new Date(value);return Number.isNaN(date.getTime())?value:date.toLocaleString()}
function permission(value:unknown):string{if(value===true||value==='granted'||value==='authorized')return'已有权限';if(value===false||value==='denied')return'没有可用权限';if(value==='not_checked'||value==null)return'尚未检查';return typeof value==='string'?value:'已完成只读检查'}

/** Local, explicitly selected accessibility context. Opening this component only
 * reads host metadata and retained records; it never starts a native collector. */
export function ComputerHistory({currentScope,onReferenced}:{currentScope?:Scope;onReferenced?:(scope:Scope)=>void}){
 const [view,setView]=useState<Status>(),[drafts,setDrafts]=useState<DraftApplication[]>([]),[draftRevision,setDraftRevision]=useState<Revision>(null),[applicationsReviewed,setApplicationsReviewed]=useState(false)
 const [inspection,setInspection]=useState<Inspection>(),[inspectionReviewed,setInspectionReviewed]=useState(false),[detected,setDetected]=useState('')
 const [timeline,setTimeline]=useState<Timeline>(),[query,setQuery]=useState(''),[appliedQuery,setAppliedQuery]=useState(''),[offset,setOffset]=useState(0),[selected,setSelected]=useState<Record<string,HistoryEvent>>({}),[detail,setDetail]=useState<HistoryEvent>()
 const [grant,setGrant]=useState<Grant>(),[grantReviewed,setGrantReviewed]=useState(false),[referenceReviewed,setReferenceReviewed]=useState(false),[exportReviewed,setExportReviewed]=useState(false)
 const [confirmation,setConfirmation]=useState<ConfirmAction>(),[actionReviewed,setActionReviewed]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState(''),[message,setMessage]=useState('')
 const alive=useRef(false),lock=useRef(false),initial=useRef(true),readGeneration=useRef(0),timelineGeneration=useRef(0),scopeKey=JSON.stringify([currentScope?.projectId,currentScope?.threadId]),scopeRef=useRef(scopeKey),dirtyRef=useRef(false);scopeRef.current=scopeKey
 const records=Object.values(selected),dirty=Boolean(view&&JSON.stringify(drafts)!==JSON.stringify(draftOf(view.configuration.applications))),conflict=Boolean(view&&draftRevision!==view.configuration.revision)
 dirtyRef.current=dirty
 let validation='';try{applicationValues(drafts)}catch(error){validation=String(error).replace(/^Error: /,'')}
 const refresh=async(resetDraft=false)=>{
  const generation=++readGeneration.current,value=statusValue(await api<Status>())
  if(!alive.current||generation!==readGeneration.current)return value
  setView(value);if(initial.current||resetDraft||!dirtyRef.current){setDrafts(draftOf(value.configuration.applications));setDraftRevision(value.configuration.revision);setApplicationsReviewed(false);initial.current=false}return value
 }
 const loadTimeline=async(search=appliedQuery,start=offset)=>{
  const generation=++timelineGeneration.current,value=await api<Timeline>('/timeline?'+new URLSearchParams({q:search,offset:String(start),limit:'50'}))
  if(!value||!Array.isArray(value.events)||!Object.prototype.hasOwnProperty.call(value,'revision')||!['string','number'].includes(typeof value.epoch)||value.events.some(event=>!event||!['id','observed_at','received_at','app_id','name','trigger','title','text'].every(field=>typeof event[field as keyof HistoryEvent]==='string')||!['string','number'].includes(typeof event.source_version))||value.next_offset!==null&&(!Number.isInteger(value.next_offset)||value.next_offset<0))throw Error('时间线格式无效')
  if(alive.current&&generation===timelineGeneration.current){setTimeline(value);setOffset(start);setAppliedQuery(search)}return value
 }
 const loadGrant=async(scope:Scope|undefined=currentScope)=>{
  if(!scope?.threadId){setGrant(undefined);return}
  const key=JSON.stringify([scope.projectId,scope.threadId]),value=await api<Grant>('/grant?'+new URLSearchParams({project_id:scope.projectId,thread_id:scope.threadId}))
  if(!value||typeof value.enabled!=='boolean'||typeof value.root!=='string'||typeof value.fingerprint!=='string'||!Object.prototype.hasOwnProperty.call(value,'revision'))throw Error('项目读取授权格式无效')
  if(alive.current&&scopeRef.current===key)setGrant(value)
 }
 useEffect(()=>{alive.current=true;void Promise.all([refresh(true),loadTimeline('',0)]).catch(error=>{if(alive.current)setError(String(error))});return()=>{alive.current=false;readGeneration.current++}},[])
 useEffect(()=>{setGrant(undefined);setGrantReviewed(false);setReferenceReviewed(false);void loadGrant().catch(error=>{if(alive.current&&scopeRef.current===scopeKey)setError(String(error))})},[scopeKey])
 const run=async(task:()=>Promise<void>)=>{if(lock.current)return;lock.current=true;setBusy(true);setError('');setMessage('');try{await task()}catch(error){if(alive.current)setError(String(error))}finally{lock.current=false;if(alive.current)setBusy(false)}}
 const change=(index:number,patch:Partial<DraftApplication>)=>{setDrafts(values=>values.map((app,n)=>n===index?{...app,...patch}:app));setApplicationsReviewed(false);setConfirmation(undefined);setActionReviewed(false)}
 const choose=(event:HistoryEvent,enabled:boolean)=>{if(enabled&&!selected[event.id]&&records.length>=50){setError('每次最多选择50条记录，请分批导出或引用');return}setSelected(values=>{const next={...values};if(enabled)next[event.id]={...event};else delete next[event.id];return next});setReferenceReviewed(false);setExportReviewed(false)}
 const ask=(kind:ConfirmAction['kind'],ids?:string[])=>{if(view)setConfirmation({kind,ids,configurationRevision:view.configuration.revision,timelineRevision:timeline?.revision??null});setActionReviewed(false)}
 const execute=async()=>{
  if(!view||!confirmation||!actionReviewed)return
  const action=confirmation;if(action.kind==='start'&&(dirty||conflict))throw Error('采集范围草稿尚未保存，请重新核对后开始')
  await api('/'+action.kind,{revision:action.configurationRevision,reviewed:true,...(['delete','clear'].includes(action.kind)?{timeline_revision:action.timelineRevision,...(action.ids?{ids:action.ids}:{})}:{})})
  if(!alive.current)return
  setConfirmation(undefined);setActionReviewed(false);setInspectionReviewed(false)
  if(action.kind==='delete'){setSelected(values=>Object.fromEntries(Object.entries(values).filter(([id])=>!action.ids?.includes(id))));if(detail&&action.ids?.includes(detail.id))setDetail(undefined)}
  if(action.kind==='clear'){setSelected({});setDetail(undefined);setReferenceReviewed(false);setExportReviewed(false)}
  await refresh(true);await loadTimeline(appliedQuery,action.kind==='clear'?0:offset);setMessage(action.kind==='clear'?'记录已清空，采集已暂停。':action.kind==='delete'?'所选记录已删除，采集已暂停。':action.kind==='start'?'已请求开始，仅采集已审核范围。':action.kind==='pause'?'采集已暂停，保留记录按时过期。':'采集已停止，保留记录按时过期。')
 }
 const setReadGrant=async(enabled:boolean)=>{
  if(!grant||!currentScope?.threadId||enabled&&!grantReviewed)return
  const scope={...currentScope},key=scopeKey,value=await api<Grant>('/grant',{project_id:scope.projectId,thread_id:scope.threadId,revision:grant.revision,root:grant.root,fingerprint:grant.fingerprint,reviewed:true,enabled},'PUT')
  if(alive.current&&scopeRef.current===key){setGrant(value);setGrantReviewed(false);setReferenceReviewed(false);setMessage(enabled?'当前项目在此目录授权下已获读取许可；记录不会自动注入模型。':'当前项目的读取授权已撤销。')}
 }
 const reference=async()=>{
  if(!currentScope?.threadId||!grant?.enabled||!referenceReviewed||!records.length)return
  const scope={...currentScope},key=scopeKey,refs=records.map(({id,source_version})=>({id,source_version})),result=await api<{attachments:AttachmentRef[];text:string}>('/reference',{project_id:scope.projectId,thread_id:scope.threadId,root:grant.root,fingerprint:grant.fingerprint,grant_revision:grant.revision,reviewed:true,records:refs})
  if(!Array.isArray(result.attachments)||typeof result.text!=='string')throw Error('引用回执格式无效')
  if(!alive.current||scopeRef.current!==key)throw Error('聊天已切换，引用结果没有加入当前聊天。请在原聊天中核对。')
  window.dispatchEvent(new CustomEvent('nexus:artifact-annotation',{detail:{...scope,anchor:{kind:'local_computer_history',records:refs,timeline_epoch:timeline?.epoch},text:result.text,attachments:result.attachments}}));setReferenceReviewed(false);setMessage('冻结文本附件已加入当前聊天草稿，请核对后自行发送。');onReferenced?.(scope)
 }
 const exportRecords=async()=>{
  if(!exportReviewed||!records.length)return
  const result=await api<{name:string;text:string;mime_type:string}>('/export',{reviewed:true,records:records.map(({id,source_version})=>({id,source_version}))})
  if(result.mime_type!=='text/plain'||typeof result.text!=='string')throw Error('导出回执格式无效')
  const url=URL.createObjectURL(new Blob([result.text],{type:'text/plain;charset=utf-8'})),link=document.createElement('a');link.href=url;link.download=String(result.name||'computer-history.txt').replace(/[\\/\u0000-\u001f]/g,'_');link.click();setTimeout(()=>URL.revokeObjectURL(url),1000);if(alive.current){setExportReviewed(false);setMessage('已导出独立文本副本；该文件不会随48小时记录清理自动删除。')}
 }
 return <section className="settings-section computer-history" aria-label="本机 Computer History"><header className="settings-section-header"><h2>Computer History</h2></header>
  <p>独立的 NEXUS 本地功能（非第一方服务）。仅在明确开启后记录所选应用的有限可见文本片段；默认关闭，重启后暂停。打开此页不会启动采集，也不会请求系统权限。</p>
  <p>原始记录最多保留 48 小时；采集许可与项目读取授权相互独立。记录不会自动发送给模型，也不用于本地记忆学习。</p>
  {error?<p role="alert" className="computer-history-error">{error}</p>:null}{message?<p role="status">{message}</p>:null}
  {!view?<button disabled={busy} onClick={()=>void run(async()=>{await refresh(true);await loadTimeline('',0)})}>重新读取 Computer History 状态</button>:<>
   <div className="computer-history-status" role="status"><strong>{view.state==='running'?'采集中':view.state==='paused'?'已暂停':'已关闭'}</strong><span>采集进程：{view.collector_active?'运行中':'未运行'}</span><span>本地助手：{view.helper_available?'可用':'不可用'}</span><span>记录：{view.count} 条</span><span>系统权限：{permission(view.permissions)}</span></div>
   {view.notice?<p>{view.notice}</p>:null}{view.configuration.last_error?<p role="alert">{view.configuration.last_error}</p>:null}
   <p>保留上限：{view.retention_hours} 小时、{view.event_limit} 条、{(view.byte_limit/1_000_000).toLocaleString()} MB，以最先达到者为准。删除或清空会暂停采集，使旧历史附件失效；已发送聊天和导出的磁盘副本无法追溯收回。</p>
   <button disabled={busy} onClick={()=>void run(async()=>{await refresh();await loadTimeline()})}>刷新状态与时间线</button>
   <fieldset disabled={busy} className="computer-history-apps"><legend>采集范围</legend><p>应用用 bundle ID 标识。浏览器只记录逐项列明的网站主机名；不接受通配符、路径、查询或端口。</p>
    <label><input type="checkbox" checked={inspectionReviewed} onChange={event=>setInspectionReviewed(event.target.checked)}/>允许只读检查已有系统权限和应用列表，不读取窗口正文</label>
    <button disabled={!inspectionReviewed} onClick={()=>void run(async()=>{const value=await api<Inspection>('/inspect',{revision:view.configuration.revision,reviewed:true});if(!Array.isArray(value.apps))throw Error('应用检查结果格式无效');setInspection(value);setInspectionReviewed(false)})}>检查已有权限与应用</button>
    {inspection?<><p>辅助功能：{permission(inspection.accessibility)}。本页不请求授权；需要时请自行到系统设置管理。</p><label>从已检测应用添加<select aria-label="已检测应用" value={detected} onChange={event=>setDetected(event.target.value)}><option value="">选择应用</option>{inspection.apps.filter(app=>!drafts.some(draft=>draft.app_id===app.app_id)).map(app=><option key={app.app_id} value={app.app_id}>{app.name} · {app.app_id}{app.browser?'（浏览器）':''}</option>)}</select></label><button disabled={!detected||drafts.length>=32} onClick={()=>{const app=inspection.apps.find(app=>app.app_id===detected);if(app){setDrafts(values=>[...values,{...app,hostsText:''}]);setDetected('');setApplicationsReviewed(false)}}}>添加已检测应用</button></>:null}
    {drafts.map((app,index)=><fieldset key={index} className="computer-history-app"><legend>应用 {index+1}</legend><label>应用名称<input aria-label={`应用${index+1}名称`} value={app.name} maxLength={120} onChange={event=>change(index,{name:event.target.value})}/></label><label>Bundle ID<input aria-label={`应用${index+1}标识`} value={app.app_id} maxLength={240} placeholder="com.example.App" onChange={event=>change(index,{app_id:event.target.value})}/></label><label><input type="checkbox" aria-label={`应用${index+1}是浏览器`} checked={app.browser} onChange={event=>change(index,{browser:event.target.checked,hostsText:''})}/>这是浏览器，仅记录指定网站</label>{app.browser?<label>精确网站主机名，每行一个<textarea aria-label={`应用${index+1}网站范围`} value={app.hostsText} spellCheck={false} placeholder="docs.example.com" onChange={event=>change(index,{hostsText:event.target.value})}/></label>:null}<button onClick={()=>{setDrafts(values=>values.filter((_,n)=>n!==index));setApplicationsReviewed(false)}}>移除应用 {index+1}</button></fieldset>)}
    <button disabled={drafts.length>=32} onClick={()=>{setDrafts(values=>[...values,{app_id:'',name:'',browser:false,hostsText:''}]);setApplicationsReviewed(false)}}>手工添加应用</button>
    {validation?<p role="alert">{validation}</p>:null}{conflict?<p role="alert">配置版本已变化，请先核对当前状态；旧草稿不能覆盖新版本。</p>:null}
    <label><input type="checkbox" checked={applicationsReviewed} onChange={event=>setApplicationsReviewed(event.target.checked)}/>已核对应用、网站范围与可见文本采集影响</label><button disabled={!dirty||!!validation||!applicationsReviewed||conflict} onClick={()=>void run(async()=>{await api('',{revision:draftRevision,reviewed:true,applications:applicationValues(drafts)},'PUT');await refresh(true);setMessage('采集范围已保存；开始采集仍需单独审核。')})}>保存采集范围</button><button disabled={!dirty&&!conflict} onClick={()=>void run(async()=>{await refresh(true)})}>放弃应用草稿并重新读取</button>
   </fieldset>
   <div className="computer-history-controls"><button disabled={busy||dirty||conflict||!view.helper_available||!view.configuration.applications.length||view.collector_active} onClick={()=>ask('start')}>开始采集</button><button disabled={busy||!view.collector_active} onClick={()=>ask('pause')}>暂停采集</button><button disabled={busy||view.state==='off'} onClick={()=>ask('stop')}>停止采集</button><button disabled={busy||!timeline} onClick={()=>ask('clear')}>清空记录并暂停采集</button></div>
   {confirmation?<section className="computer-history-confirm" aria-label="Computer History 操作审核"><p>{confirmation.kind==='start'?'将开始采集已保存范围中的可见文本。':confirmation.kind==='pause'?'将暂停新记录，已有记录仍按48小时期限过期。':confirmation.kind==='stop'?'将关闭采集，已有记录仍按48小时期限过期。':confirmation.kind==='clear'?'将永久删除全部原始记录并暂停采集。旧历史附件失效；已经发送的聊天与导出副本无法收回。':`将永久删除 ${confirmation.ids?.length||0} 条记录并暂停采集。旧历史附件失效；已经发送的聊天与导出副本无法收回。`}</p><label><input type="checkbox" disabled={busy} checked={actionReviewed} onChange={event=>setActionReviewed(event.target.checked)}/>已核对本次操作与影响</label><button disabled={busy||!actionReviewed} onClick={()=>void run(execute)}>确认执行</button><button disabled={busy} onClick={()=>{setConfirmation(undefined);setActionReviewed(false)}}>取消操作</button></section>:null}
   <section aria-label="Computer History 时间线"><h3>本地时间线</h3><form className="computer-history-search" onSubmit={event=>{event.preventDefault();void run(async()=>{await loadTimeline(query,0);setDetail(undefined);setReferenceReviewed(false);setExportReviewed(false)})}}><label>搜索记录<input aria-label="搜索 Computer History" value={query} onChange={event=>setQuery(event.target.value)} maxLength={500}/></label><button disabled={busy}>搜索时间线</button></form>
    {!timeline?<p>尚未取得时间线。</p>:<><p>显示 {timeline.events.length?offset+1:0}–{offset+timeline.events.length}；已选 {records.length} 条。每页最多50条，每次最多选择50条。</p>{!timeline.events.length?<p>没有匹配的保留记录。</p>:<ol className="computer-history-events">{timeline.events.map(event=><li key={event.id}><label><input type="checkbox" aria-label={`选择记录 ${event.id}`} disabled={busy} checked={selected[event.id]?.source_version===event.source_version} onChange={change=>choose(event,change.target.checked)}/><span><strong>{event.name}</strong> · {time(event.observed_at)}<span>{event.title||'无标题'}</span>{event.url?<code>{event.url}</code>:null}</span></label><div><button disabled={busy} onClick={()=>setDetail(event)}>查看记录 {event.id}</button><button disabled={busy} onClick={()=>ask('delete',[event.id])}>删除记录 {event.id} 并暂停采集</button></div></li>)}</ol>}<div className="computer-history-pagination"><button disabled={busy||offset===0} onClick={()=>void run(async()=>{await loadTimeline(appliedQuery,Math.max(0,offset-50))})}>上一页记录</button><button disabled={busy||timeline.next_offset===null} onClick={()=>void run(async()=>{await loadTimeline(appliedQuery,timeline.next_offset!)})}>下一页记录</button></div></>}
    {detail?<section className="computer-history-detail" aria-label="Computer History 记录详情"><h4>{detail.name} · {detail.title||'无标题'}</h4><dl><dt>来源应用</dt><dd>{detail.app_id}</dd><dt>观察时间</dt><dd>{time(detail.observed_at)}</dd><dt>接收时间</dt><dd>{time(detail.received_at)}</dd><dt>采集触发</dt><dd>{detail.trigger}</dd><dt>来源版本</dt><dd><code>{detail.source_version}</code></dd>{detail.url?<><dt>来源网址</dt><dd>{detail.url}</dd></>:null}</dl><pre>{detail.text}</pre><button onClick={()=>setDetail(undefined)}>关闭记录详情</button></section>:null}
   </section>
   <section aria-label="Computer History 选中记录"><h3>选中记录的使用范围</h3><p>已选 {records.length} 条。引用、导出均按当前选中的来源版本处理；过期或已变更的记录会由后端拒绝，请重新核对。</p>{records.length?<><ul>{records.map(event=><li key={event.id}>{event.name} · {time(event.observed_at)} · {event.title||'无标题'}<button disabled={busy} onClick={()=>choose(event,false)}>取消选择记录 {event.id}</button></li>)}</ul><button disabled={busy} onClick={()=>{setSelected({});setReferenceReviewed(false);setExportReviewed(false)}}>清除记录选择</button><button disabled={busy||!timeline} onClick={()=>ask('delete',records.map(event=>event.id))}>删除所选记录并暂停采集</button></>:null}
    <fieldset disabled={busy}><legend>导出独立副本</legend><label><input type="checkbox" checked={exportReviewed} onChange={event=>setExportReviewed(event.target.checked)}/>已核对选中记录；理解导出文件不会随48小时记录清理删除</label><button disabled={!records.length||!exportReviewed} onClick={()=>void run(exportRecords)}>导出所选记录</button></fieldset>
    <fieldset disabled={busy}><legend>当前项目读取授权</legend>{!currentScope?.threadId?<p>先打开一个聊天，再单独审核当前项目的读取授权。</p>:<><p>项目：{currentScope.projectId} · 聊天：{currentScope.threadId}</p><button onClick={()=>void run(async()=>{setGrantReviewed(false);setReferenceReviewed(false);await loadGrant()})}>刷新当前项目读取授权</button>{!grant?<p>正在读取此聊天的授权状态。</p>:<><p>授权：{grant.enabled?'已允许此项目显式选择记录':'未授权'} · 目录：<code>{grant.root}</code></p><label><input type="checkbox" checked={grantReviewed} onChange={event=>setGrantReviewed(event.target.checked)}/>已核对当前项目和目录，允许此项目在该目录授权下读取我明确选择的保留记录</label><button disabled={grant.enabled||!grantReviewed} onClick={()=>void run(()=>setReadGrant(true))}>允许当前项目读取</button><button disabled={!grant.enabled} onClick={()=>void run(()=>setReadGrant(false))}>撤销当前项目读取授权</button><label><input type="checkbox" checked={referenceReviewed} onChange={event=>setReferenceReviewed(event.target.checked)}/>已核对所选记录、来源时间及当前聊天，允许将冻结文本附件加入待发送草稿</label><button disabled={!grant.enabled||!referenceReviewed||!records.length} onClick={()=>void run(reference)}>将所选记录加入当前聊天草稿</button></>}</>}</fieldset>
   </section>
  </>}
 </section>
}
