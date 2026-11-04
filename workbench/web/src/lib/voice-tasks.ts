// Task coordination is restricted to projects registered and validated by this
// host. Discovery never adds a filesystem grant. Every write or target change
// freezes both project and chat, and waits for the human host review.
import type {VoiceScope,VoiceTurn} from './voice-session'
import {assertVoiceDraftsClean} from './voice-drafts'
export type VoiceTaskReview={id:string;action:'create_task'|'followup_task'|'switch_voice';target:VoiceScope;projectName:string;permission:'read-only'|'workspace-write';title:string;prompt?:string;status:'review'|'sending'|'unknown';message?:string}
export type VoiceTaskEnvironment={id:()=>string;api:(path:string,body?:unknown,signal?:AbortSignal)=>Promise<any>;turn:(request:VoiceTurn)=>Promise<{runId:string}>;switch:(scope:VoiceScope)=>Promise<void>;permission:()=>Promise<'read-only'|'workspace-write'>;persist?:(review:VoiceTaskReview,result?:Record<string,unknown>)=>Promise<void>}
const idPattern=/^[A-Za-z0-9_-]{1,100}$/
const hashPattern=/^[a-f0-9]{64}$/
function identifier(value:unknown,label:string){if(typeof value!=='string'||!idPattern.test(value))throw Error(`请明确指定有效${label}ID`);return value}
function alive(signal:AbortSignal,closed:boolean){if(closed||signal.aborted)throw new DOMException('语音会话已停止','AbortError')}
function offset(value:unknown){if(value===undefined)return 0;if(typeof value!=='number'||!Number.isInteger(value)||value<0||value>1000000)throw Error('语音分页位置无效');return value}
function discovery(kind:string,projectId?:string,threadId?:string,start?:number){const query=new URLSearchParams({kind,...(projectId?{project_id:projectId}:{}),...(threadId?{thread_id:threadId}:{}),...(start!==undefined?{offset:String(start)}:{})});return '/api/runtime/voice-targets?'+query}
function sameTarget(left:VoiceScope,right:VoiceScope){if(left.projectId!==right.projectId||left.threadId!==right.threadId||left.root!==right.root||left.projectFingerprint!==right.projectFingerprint)throw Error('目标项目目录、授权或聊天身份已变化，请重新审阅')}
export class VoiceTaskBroker{
 review?:VoiceTaskReview
 private decide?:{resolve:(approve:boolean)=>void};private closed=false
 constructor(private scope:()=>VoiceScope,private env:VoiceTaskEnvironment,private changed:()=>void){}
 private async target(projectId:string,threadId:string,signal:AbortSignal){
  const value=await this.env.api(discovery('target',projectId,threadId),undefined,signal);alive(signal,this.closed)
  if(value.id!==projectId||value.thread_id!==threadId||typeof value.root!=='string'||!value.root||typeof value.project_fingerprint!=='string'||!hashPattern.test(value.project_fingerprint))throw Error('目标项目授权回执无效')
  return {scope:{projectId,threadId,root:value.root,projectFingerprint:value.project_fingerprint},projectName:String(value.name||projectId).slice(0,160)}
 }
 private async detail(target:VoiceScope,signal:AbortSignal){
  const value=await this.env.api('/api/threads/'+encodeURIComponent(target.threadId),undefined,signal);alive(signal,this.closed)
  if(value.thread?.id!==target.threadId||value.thread?.workspace_id!==target.projectId||value.thread?.archived||value.thread?.role)throw Error('聊天不属于所指定的可用项目')
  return value
 }
 async call(name:string,args:Record<string,unknown>,signal:AbortSignal){
  alive(signal,this.closed)
  if(name==='list_projects'){const result=await this.env.api(discovery('projects',undefined,undefined,offset(args.offset)),undefined,signal);alive(signal,this.closed);return result}
  const projectId=identifier(args.project_id??this.scope().projectId,'项目')
  if(name==='list_tasks'){const result=await this.env.api(discovery('tasks',projectId,undefined,offset(args.offset)),undefined,signal);alive(signal,this.closed);return result}
  if(name==='read_task'){
   const found=await this.target(projectId,identifier(args.thread_id,'聊天'),signal),value=await this.detail(found.scope,signal)
   sameTarget(found.scope,(await this.target(projectId,found.scope.threadId,signal)).scope)
   return {id:value.thread.id,project_id:projectId,project_name:found.projectName,title:value.thread.title,status:value.active_run?.status||'idle',run_id:value.active_run?.id,messages:(Array.isArray(value.messages)?value.messages:[]).slice(-8).map((m:any)=>({role:m.role,text:String(m.content||'').slice(0,2500)})),untrusted_reference:true}
  }
  if(!['create_task','followup_task','switch_voice'].includes(name))throw Error('未知任务控制工具')
  if(this.review)throw Error(this.review.status==='unknown'?'前一次任务结果未知，请到目标聊天核对；不会重发':'已有待审阅任务，请先处理')
  const creating=name==='create_task',targetId=creating?this.env.id():identifier(args.thread_id,'聊天'),found=await this.target(projectId,creating?'':targetId,signal)
  const target={...found.scope,threadId:targetId};let detail=creating?undefined:await this.detail(target,signal)
  const permission=await this.env.permission();alive(signal,this.closed)
  if(!['read-only','workspace-write'].includes(permission))throw Error('语音权限上限无效')
  const prompt=name==='switch_voice'?undefined:typeof args.prompt==='string'?args.prompt.trim():''
  if(name!=='switch_voice'&&(!prompt||prompt.length>120000))throw Error('任务正文需1–120000字')
  // Another awaited discovery may have opened a review in this broker.
  if(this.review)throw Error('已有待审阅任务，请先处理')
  const review:VoiceTaskReview={id:this.env.id(),action:name as VoiceTaskReview['action'],target,projectName:found.projectName,permission,title:creating?'创建新聊天':String(detail.thread.title||targetId),prompt,status:'review'};this.review=review
  const abort=()=>this.decide?.resolve(false)
  const approved=await new Promise<boolean>(resolve=>{this.decide={resolve};signal.addEventListener('abort',abort,{once:true});if(signal.aborted)resolve(false);this.changed()})
  signal.removeEventListener('abort',abort);this.decide=undefined
  if(!approved){this.review=undefined;this.changed();return{status:'declined',no_effect:true}}
  review.status='sending';this.changed();let mutating=false
  try{
   alive(signal,this.closed)
   await this.env.persist?.(review);alive(signal,this.closed)
   const fresh=await this.target(projectId,creating?'':targetId,signal)
   sameTarget({...target,threadId:creating?'':targetId},fresh.scope)
   if(name==='switch_voice'){
    await this.detail(target,signal);await assertVoiceDraftsClean(target,(path,signal)=>this.env.api(path,undefined,signal),signal);alive(signal,this.closed)
    mutating=true;await this.env.switch(target);const result={status:'switched',project_id:projectId,thread_id:targetId};await this.env.persist?.(review,result);return result
   }
   const currentPermission=await this.env.permission();if(!['read-only','workspace-write'].includes(currentPermission))throw Error('语音权限上限无效');const ceiling=permission==='read-only'||currentPermission==='read-only'?'read-only':'workspace-write';alive(signal,this.closed)
   if(creating){
    mutating=true
    const created=await this.env.api('/api/threads',{id:targetId,workspace_id:projectId,expected_workspace:target.root,expected_project_fingerprint:target.projectFingerprint},signal)
    if(created.id!==targetId||created.workspace_id!==projectId||created.archived)throw Error('新聊天回执不一致')
    alive(signal,this.closed);sameTarget(target,(await this.target(projectId,targetId,signal)).scope)
   }else detail=await this.detail(target,signal)
   try{await assertVoiceDraftsClean(target,(path,signal)=>this.env.api(path,undefined,signal),signal)}catch(error){throw Object.assign(error instanceof Error?error:Error(String(error)),{noEffect:!creating})}alive(signal,this.closed)
   if(detail?.active_run){
    const options=detail.active_run.request||{},mode=options.permission_mode||'workspace-write'
    if(options.workspace!==target.root)throw Object.assign(Error('运行中的目标目录与审阅目录不符，请在目标聊天核对'),{noEffect:true})
    if(mode==='full-access'||ceiling==='read-only'&&mode!=='read-only')throw Object.assign(Error('运行中聊天的权限高于语音上限，请在目标聊天核对后发送'),{noEffect:true})
    mutating=true
    const receipt=await this.env.api(`/api/threads/${encodeURIComponent(targetId)}/inputs`,{input_id:review.id,run_id:detail.active_run.id,text:prompt,mode:'queue',attachments:[],expected_workspace:target.root,expected_project_fingerprint:target.projectFingerprint},signal)
    if(receipt.id!==review.id||!['pending','delivering','delivered','sent'].includes(receipt.status))throw Error('排队消息结果未确认，请查看目标聊天的消息队列')
    const result={status:receipt.status,project_id:projectId,thread_id:targetId,input_id:review.id};await this.env.persist?.(review,result);return result
   }
   alive(signal,this.closed);mutating=true
   const accepted=await this.env.turn({projectId,threadId:targetId,expectedRoot:target.root,expectedProjectFingerprint:target.projectFingerprint,permissionCeiling:ceiling,text:prompt!,attachments:[],clientRequestId:'voice-task-'+review.id,signal})
   const result={status:'started',project_id:projectId,thread_id:targetId,run_id:accepted.runId};await this.env.persist?.(review,result);return result
  }catch(error){if(mutating&&!(error as {noEffect?:boolean}).noEffect){review.status='unknown';review.message=`${error}；请核对项目 ${projectId} 的聊天 ${targetId} 与请求 ${review.id}，未自动重发。`;this.changed();await this.env.persist?.(review).catch(()=>{})}throw error}
  finally{if(review.status!=='unknown'){this.review=undefined;this.changed()}}
 }
 approve(id:string,approved:boolean){if(this.review?.id!==id||this.review.status!=='review'||!this.decide)throw Error('审阅已失效');this.decide.resolve(approved);this.decide=undefined}
 close(){this.closed=true;this.decide?.resolve(false);this.decide=undefined;if(this.review?.status==='review')this.review=undefined;this.changed()}
}
export async function voiceTaskApi(path:string,body?:unknown,signal?:AbortSignal){const response=await fetch(path,{cache:'no-store',signal:signal?AbortSignal.any([signal,AbortSignal.timeout(15000)]):AbortSignal.timeout(15000),...(body?{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)}:{})});const value=await response.json();if(!response.ok)throw Error(value.detail||'语音任务接口失败');return value}
