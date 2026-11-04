import {useEffect,useRef,useState} from 'react'
import {devApi,type DevScope} from '../lib/developer'
import {uploadAttachments,type AttachmentRef} from '../lib/attachments'
import type {ConversationMessage} from '../types'

type Props={threadId:string;projectId:string;isolation:'shared'|'worktree';message:ConversationMessage;regenerate:boolean;onClose:()=>void;onPrepared:(threadId:string,text:string,attachments:AttachmentRef[])=>Promise<void>}
type Preview={digest:string;retained_runs:number;visible_runs:number;file_effect:string;history_effect:string}
async function workflow(id:string,suffix:string,body?:unknown){
 const response=await fetch(`/api/threads/${encodeURIComponent(id)}/workflow${suffix}`,body===undefined?undefined:{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)})
 const result=await response.json();if(!response.ok)throw Error(result.detail||'无法准备重发');return result
}
async function copyFiles(scope:DevScope,items:AttachmentRef[]):Promise<File[]>{
 return Promise.all(items.map(async item=>{const value=await devApi(scope,`attachments/${encodeURIComponent(item.id)}`)
  const name=value.attachment?.name||'附件'
  if(typeof value.image_url==='string'&&/^data:image\/(png|jpeg);base64,/.test(value.image_url)){const raw=atob(value.image_url.split(',')[1]);return new File([Uint8Array.from(raw,c=>c.charCodeAt(0))],name,{type:value.image_url.slice(5,value.image_url.indexOf(';'))})}
  if(value.attachment?.kind==='document'&&typeof value.artifact?.data==='string'){const raw=atob(value.artifact.data);return new File([Uint8Array.from(raw,c=>c.charCodeAt(0))],name,{type:value.attachment.mime_type||'application/octet-stream'})}
  if(typeof value.content==='string')return new File([value.content],name,{type:'text/plain;charset=utf-8'})
  throw Error('此附件暂不支持重发，请在新聊天重新添加')
 }))
}
export function MessageRetry({threadId,projectId,isolation,message,regenerate,onClose,onPrepared}:Props){
 const dialog=useRef<HTMLDialogElement>(null)
 const key=`nexus:message-retry:${threadId}:${message.run_id}`
 const saved=()=>{try{return JSON.parse(sessionStorage.getItem(key)||'null')}catch{return null}}
 const [text,setText]=useState(()=>saved()?.text??message.content),[preview,setPreview]=useState<Preview|null>(null),[reviewed,setReviewed]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState(''),[resultThread,setResultThread]=useState(()=>saved()?.resultThread||'')
 const [operationId]=useState(()=>saved()?.operationId||crypto.randomUUID()),[uncertain,setUncertain]=useState(()=>!!saved()&&!saved()?.resultThread)
 const request={action:'fork',isolation,before_run_id:message.run_id}
 const canSubmit=!!text.trim()||!!message.attachments?.length
 useEffect(()=>{dialog.current?.showModal()},[])
 async function prepare(){setBusy(true);setError('');setReviewed(false);try{setPreview(await workflow(threadId,'/preview',{request}))}catch(e){setError(String(e))}finally{setBusy(false)}}
 async function reconcile(){setBusy(true);setError('');try{const state=await workflow(threadId,'');const op=state.operations.find((item:{id:string})=>item.id===operationId);if(op?.status==='completed'&&typeof op.result?.thread_id==='string'){setResultThread(op.result.thread_id);setUncertain(false);sessionStorage.setItem(key,JSON.stringify({operationId,text,resultThread:op.result.thread_id}))}else setError(op?`操作 ${operationId} 尚未确认：${op.error||op.status}`:`没有已确认回执。请保留操作编号 ${operationId}，核对会话记录后再处理。`)}catch(e){setError(String(e))}finally{setBusy(false)}}
 async function submit(){if(!preview||!reviewed||!canSubmit||busy||uncertain)return;setBusy(true);setError('');let forked=resultThread
  try{
   // Read exact immutable snapshots before forking; never re-read original paths.
   const files=await copyFiles({projectId,threadId},message.attachments||[])
   if(!forked){sessionStorage.setItem(key,JSON.stringify({operationId,text}));setUncertain(true);const result=await workflow(threadId,'',{request,operation_id:operationId,digest:preview.digest,reviewed:true});forked=result.thread_id;setResultThread(forked);sessionStorage.setItem(key,JSON.stringify({operationId,text,resultThread:forked}));setUncertain(false)}
   // Attachments have per-chat authority. Mint new references for the explicit
   // user retry rather than silently reusing another chat's attachment IDs.
   const attachments=files.length?await uploadAttachments({projectId,threadId:forked},files):[]
   await onPrepared(forked,text,attachments.map(({id})=>({id})))
   sessionStorage.removeItem(key)
  }catch(e){setError(`${String(e)}${forked?`。分叉聊天 ${forked} 已保留，可重试准备附件。`:`。操作编号 ${operationId}；结果未确认时不会自动重放。`}`)}finally{setBusy(false)}
 }
 return <dialog ref={dialog} className="model-settings" aria-label={regenerate?'重新生成回复':'编辑并重发消息'} onCancel={e=>{e.preventDefault();if(!busy)onClose()}}><header><h2>{regenerate?'重新生成回复':'编辑并重发消息'}</h2><button disabled={busy} onClick={onClose}>关闭</button></header>
  <p>从这一轮之前分叉为新聊天，再发送下面的要求。原聊天和证据保留，文件及外部操作不回退。</p>
  <label>重发的任务<textarea aria-label="重发的任务" disabled={busy} value={text} onChange={e=>setText(e.target.value)} rows={6} maxLength={100000}/></label>
  {message.attachments?.length?<p>将复制 {message.attachments.length} 个不可变附件快照到新聊天。</p>:null}
  {uncertain?<><p>已有待核对操作：{operationId}</p><button disabled={busy} onClick={()=>void reconcile()}>核对重发操作回执</button></>:<>
   <button disabled={busy||!canSubmit||!message.run_id} onClick={()=>void prepare()}>预览重发分叉</button>
   {preview?<section aria-label="重发分叉预览"><p>保留 {preview.retained_runs} / {preview.visible_runs} 轮上下文。{preview.history_effect}</p><p>{preview.file_effect}</p><label><input aria-label="确认重发分叉影响" type="checkbox" disabled={busy} checked={reviewed} onChange={e=>setReviewed(e.target.checked)}/>已核对上下文边界与文件影响</label><button disabled={busy||!reviewed||!canSubmit} onClick={()=>void submit()}>{busy?'正在准备…':resultThread?'在已创建聊天继续重发':'创建分叉并重发'}</button></section>:null}
  </>}{error?<p role="alert">{error}</p>:null}</dialog>
}
