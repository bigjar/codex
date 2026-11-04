import type {VoiceRun,VoiceScope,VoiceTurn} from './voice-session'
import type {PermissionMode,ExecutionMode} from '../types'
import {assertVoiceDraftsClean} from './voice-drafts'
// A voice session keeps its original scope while the visible chat changes.
// Submit exactly once; the ordinary UI SSE/controller never owns this request.
export async function submitScopedVoiceTurn(request:VoiceTurn,permission:PermissionMode,execution:ExecutionMode):Promise<{runId:string}>{
 if(request.signal.aborted)throw new DOMException('Aborted','AbortError')
 const detailResponse=await fetch(`/api/threads/${encodeURIComponent(request.threadId)}`,{signal:request.signal,cache:'no-store'}),detail=await detailResponse.json()
 if(!detailResponse.ok)throw Error(detail.detail||'无法读取绑定的语音聊天')
 if(detail.thread.workspace_id!==request.projectId||detail.thread.archived)throw Error('语音聊天范围或可用性已变化')
 if(detail.active_run)throw Error('原语音聊天已有运行，请先等待或明确跟进')
 await assertVoiceDraftsClean({...request,root:request.expectedRoot},async(path,signal)=>{const response=await fetch(path,{signal,cache:'no-store'}),value=await response.json();if(!response.ok)throw Error(value.detail||'无法核对目标聊天草稿');return value},request.signal)
 if(request.expectedRoot||request.expectedProjectFingerprint){const response=await fetch(`/api/runtime/projects/${encodeURIComponent(request.projectId)}/dev/media?thread_id=${encodeURIComponent(request.threadId)}`,{signal:request.signal,cache:'no-store'}),current=await response.json();if(!response.ok||request.expectedRoot&&current.root!==request.expectedRoot||request.expectedProjectFingerprint&&current.project_fingerprint!==request.expectedProjectFingerprint)throw Error('语音目标目录或项目授权与审核时不一致，请重新核对')}
 const options=detail.run_options||{},body={...options,operation:undefined,prompt:request.text,attachments:request.attachments,thread_id:request.threadId,workspace_id:request.projectId,isolation:detail.thread.isolation||options.isolation||'shared',permission_mode:permission==='read-only'||request.permissionCeiling==='read-only'||options.permission_mode==='read-only'?'read-only':'workspace-write',full_access_approved:false,expected_workspace:request.expectedRoot,expected_project_fingerprint:request.expectedProjectFingerprint,execution_mode:execution,client_request_id:request.clientRequestId}
 let posted=false
 try{
  if(request.signal.aborted)throw new DOMException('Aborted','AbortError')
  posted=true
  const response=await fetch('/api/runs/stream',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body),signal:AbortSignal.any([request.signal,AbortSignal.timeout(20000)])})
  if(!response.ok){const v=await response.json().catch(()=>({}));throw Object.assign(Error(v.detail||'语音任务提交失败'),{definitive:response.status<500})}
  const runId=response.headers.get('x-workbench-run-id')
  void response.body?.cancel().catch(()=>{})
  if(!runId)throw Error('语音提交没有不可变运行回执')
  const receipt=await fetch(`/api/runs/${encodeURIComponent(runId)}`,{cache:'no-store',signal:AbortSignal.timeout(5000)}).then(async r=>{if(!r.ok)throw Error('语音回执查询失败');return r.json()})
  if(receipt.thread_id!==request.threadId||receipt.request.workspace_id!==request.projectId||receipt.request.client_request_id!==request.clientRequestId)throw Error('语音回执与原请求不一致')
  if(request.signal.aborted){if(['running','waiting'].includes(receipt.status)){const stopped=await fetch(`/api/runs/${encodeURIComponent(runId)}/cancel`,{method:'POST',signal:AbortSignal.timeout(5000)});if(!stopped.ok)throw Error('原语音提交的停止尚未确认')}throw Object.assign(Error('语音已停止，原提交已核对'),{definitive:true})}
  return{runId}
 }catch(error){if(!posted||(error as {definitive?:boolean}).definitive)throw error;const found=await recoverVoiceSubmission(request,request.clientRequestId);throw Object.assign(Error(found?`语音提交回执已核对并取消 ${found}；没有重发。`:'语音提交结果未知，请核对原聊天；没有重发。'),{unknown:true})}
}
// Receipt-only recovery after the single POST. Never resubmit a voice turn.
export async function recoverVoiceSubmission(scope:Pick<VoiceScope,'projectId'|'threadId'>,clientRequestId:string,timeoutMs=30000):Promise<string|undefined>{
 const deadline=Date.now()+timeoutMs
 while(Date.now()<deadline){
  try{
   const response=await fetch(`/api/runs?thread_id=${encodeURIComponent(scope.threadId)}`,{cache:'no-store',signal:AbortSignal.timeout(2000)})
   if(response.ok){const body=await response.json();const run=(body.runs as (VoiceRun&{request:VoiceRun['request']&{client_request_id?:string}})[]).find(run=>run.thread_id===scope.threadId&&run.request.workspace_id===scope.projectId&&run.request.client_request_id===clientRequestId)
    if(run){if(['running','waiting'].includes(run.status)){const stopped=await fetch(`/api/runs/${encodeURIComponent(run.id)}/cancel`,{method:'POST',signal:AbortSignal.timeout(3000)});if(!stopped.ok)throw Error('绑定语音运行的取消回执未确认')}return run.id}
   }
  }catch{/* Only the immutable request receipt is polled; no POST is replayed. */}
  await new Promise(resolve=>setTimeout(resolve,250))
 }
 return undefined
}
