import type { RunOptions, ExecutionMode, PermissionMode, RunEvent, ScheduledTask, ThreadDetail } from '../types'

type ConnectionListener=(state:'connected'|'reconnecting')=>void
function delay(ms:number,signal?:AbortSignal){return new Promise<void>((resolve,reject)=>{if(signal?.aborted){reject(new DOMException('Aborted','AbortError'));return}const abort=()=>{clearTimeout(timer);reject(new DOMException('Aborted','AbortError'))};const timer=setTimeout(()=>{signal?.removeEventListener('abort',abort);resolve()},ms);signal?.addEventListener('abort',abort,{once:true})})}
async function readEvents(response:Response,onEvent:(event:RunEvent)=>void,signal?:AbortSignal){
 if(!response.body)throw Error('事件连接不可用')
 const reader=response.body.getReader(),decoder=new TextDecoder();let buffer='',terminal=false
 const abort=()=>void reader.cancel().catch(()=>{});signal?.addEventListener('abort',abort,{once:true})
 try{while(!signal?.aborted){let timeout:ReturnType<typeof setTimeout>|undefined;const {value,done}=await Promise.race([reader.read(),new Promise<never>((_,reject)=>{timeout=setTimeout(()=>reject(Error('事件心跳超时')),25000)})]).finally(()=>clearTimeout(timeout));if(signal?.aborted)break;buffer+=decoder.decode(value??new Uint8Array(),{stream:!done});const lines=buffer.split('\n');buffer=lines.pop()||'';for(const line of lines){if(!line.trim())continue;const event=JSON.parse(line) as RunEvent;if(event.kind==='stream_heartbeat')continue;onEvent(event);terminal ||= event.kind==='run_complete'}if(done)break}if(buffer.trim()){const event=JSON.parse(buffer) as RunEvent;if(event.kind!=='stream_heartbeat'){onEvent(event);terminal ||=event.kind==='run_complete'}}return terminal}finally{signal?.removeEventListener('abort',abort);void reader.cancel().catch(()=>{})}
}
export async function streamGraphRun(prompt:string,threadId:string,permissionMode:PermissionMode,fullAccessApproved:boolean,executionMode:ExecutionMode,onEvent:(event:RunEvent)=>void,signal?:AbortSignal,options?:RunOptions,onConnection?:ConnectionListener,onAccepted?:(id:string)=>void,operation?:'compact',attachments:import('./attachments').AttachmentRef[]=[],submission?:{clientRequestId:string;singlePost:true}){
 // History includes fields outside the composer options. A prior run's duration
 // is not a duration selected for this new submission.
 const request={...options,budget_seconds:undefined,expected_workspace:undefined,expected_project_fingerprint:undefined,operation,prompt,attachments,thread_id:threadId,permission_mode:permissionMode,full_access_approved:fullAccessApproved,execution_mode:executionMode,client_request_id:submission?.clientRequestId||crypto.randomUUID()}
 let rid='',after=-1,attempt=0
 const receive=(event:RunEvent)=>{if(event.run_id&&!rid){rid=event.run_id;onAccepted?.(rid)}if(event.seq!==undefined){if(event.seq<=after)return;after=event.seq}onEvent(event)}
 while(!signal?.aborted&&!rid){try{
  const response=await fetch('/api/runs/stream',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(request),signal})
  if(!response.ok){const body=await response.json().catch(()=>({}));throw Object.assign(Error(body.detail||'任务设置无效'),{permanent:response.status<500})}
  rid=response.headers.get('x-workbench-run-id')||'';if(rid)onAccepted?.(rid);onConnection?.('connected')
  if(await readEvents(response,receive,signal))return
  if(submission&&!rid)throw Object.assign(Error('语音提交回执未知，禁止自动重发'),{unknown:true})
 }catch(error){if(signal?.aborted)return;if((error as {permanent?:boolean}).permanent)throw error;if(submission&&!rid)throw Object.assign(Error('语音提交回执未知，禁止自动重发'),{unknown:true});if(rid)onConnection?.('reconnecting');}
 if(!rid){onConnection?.('reconnecting');await delay(Math.min(5000,250*2**Math.min(attempt++,5)),signal)}
 }
 if(rid&&!signal?.aborted)await followRun(rid,receive,signal,after,onConnection)
}

export async function resolveToolApproval(approvalId: string, approved: boolean, scope: 'once' | 'run' | 'turn' | 'session' = 'once') {
  const response = await fetch(`/api/approvals/${approvalId}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ approved, scope }),
  })
  if (!response.ok) {
    const payload = await response.json().catch(() => ({}))
    throw new Error(payload.detail ?? '审批请求处理失败')
  }
}

export async function answerUserQuestion(questionRequestId: string, answers: Record<string, string>) {
  const response = await fetch(`/api/questions/${questionRequestId}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ answers }),
  })
  if (!response.ok) {
    const payload = await response.json().catch(() => ({}))
    throw new Error(payload.detail ?? '提交回答失败')
  }
}

export async function elicitationApi(request:import('../types').ElicitationRequest,method:'GET'|'POST'|'PATCH',body:Record<string,unknown>={}){
 const scope={run_id:request.runId,thread_id:request.threadId}
 const response=await fetch(`/api/elicitations/${encodeURIComponent(request.id)}${method==='GET'?'?'+new URLSearchParams(scope):''}`,method==='GET'?{}:{method,headers:{'Content-Type':'application/json'},body:JSON.stringify({...scope,...body})})
 const value=await response.json();if(!response.ok)throw Error(value.detail||'MCP表单操作失败');return value
}

export async function fetchThreads(signal?: AbortSignal) {
  const response = await fetch('/api/threads', { signal })
  if (!response.ok) throw new Error('无法读取对话列表')
  const payload = await response.json() as { threads: ThreadDetail['thread'][] }
  return payload.threads
}

export async function fetchThread(threadId: string, signal?: AbortSignal) {
  const response = await fetch(`/api/threads/${encodeURIComponent(threadId)}`, { signal })
  if (!response.ok) throw new Error(response.status === 404 ? '对话不存在' : '无法读取对话历史')
  return response.json() as Promise<ThreadDetail>
}

export async function fetchScheduledTasks(signal?: AbortSignal) {
  const response = await fetch('/api/scheduled-tasks', { signal })
  if (!response.ok) throw new Error('无法读取定时任务列表')
  const payload = await response.json() as { tasks: ScheduledTask[] }
  return payload.tasks
}

export async function saveScheduledTask(taskId:string|null,body:Record<string,unknown>){
 const response=await fetch('/api/scheduled-tasks'+(taskId?'/'+encodeURIComponent(taskId):''),{method:taskId?'PATCH':'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})
 const payload=await response.json();if(!response.ok)throw Error(payload.detail||'无法保存计划');return payload.task as ScheduledTask
}
export async function cancelScheduledTask(taskId:string){
 const response=await fetch('/api/scheduled-tasks/'+encodeURIComponent(taskId)+'/cancel',{method:'POST'});const payload=await response.json();if(!response.ok)throw Error(payload.detail||'停止计划失败');return payload.task as ScheduledTask
}
export async function scheduleNotices(){const response=await fetch('/api/schedule-notices');if(!response.ok)throw Error('无法读取计划通知');const data=await response.json();return Array.isArray(data.notices)?data.notices:[]}
export async function readScheduleNotice(id:string){const response=await fetch('/api/schedule-notices/'+encodeURIComponent(id)+'/read',{method:'POST'});if(!response.ok)throw Error('无法标记通知');}

export async function setScheduledTaskEnabled(taskId: string, enabled: boolean) {
  const response = await fetch(`/api/scheduled-tasks/${encodeURIComponent(taskId)}`, {
    method: 'PATCH',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ enabled }),
  })
  const payload = await response.json().catch(() => ({}))
  if (!response.ok) throw new Error(payload.detail ?? '无法更新定时任务')
  return payload.task as ScheduledTask
}

export async function deleteScheduledTask(taskId: string) {
  const response = await fetch(`/api/scheduled-tasks/${encodeURIComponent(taskId)}`, {
    method: 'DELETE',
  })
  const payload = await response.json().catch(() => ({}))
  if (!response.ok) throw new Error(payload.detail ?? '无法删除定时任务')
}

export async function followRun(runId:string,onEvent:(event:RunEvent)=>void,signal?:AbortSignal,after=-1,onConnection?:ConnectionListener){
 let cursor=after,attempt=0
 const receive=(event:RunEvent)=>{if(event.seq!==undefined){if(event.seq<=cursor)return;cursor=event.seq}onEvent(event)}
 while(!signal?.aborted){try{
  const snapshot=await fetch(`/api/runs/${encodeURIComponent(runId)}`,{signal})
  if(snapshot.ok){const run=await snapshot.json();for(const interaction of run.interactions||[])receive({...interaction.payload,revision:interaction.revision,draft:interaction.draft,run_id:runId,recovery:true})}
  const response=await fetch(`/api/runs/${encodeURIComponent(runId)}/events?after=${cursor}`,{signal})
  if(!response.ok){if(response.status===404){throw Object.assign(Error('运行记录不存在'),{permanent:true})}throw Error('事件连接暂时不可用')}
  onConnection?.('connected');attempt=0
  if(await readEvents(response,receive,signal))return
  if(signal?.aborted)return
  const latest=await fetch(`/api/runs/${encodeURIComponent(runId)}`,{signal});if(!latest.ok)throw Error('运行状态暂时不可用');const run=await latest.json()
  if(!['running','waiting'].includes(run.status)){onEvent({kind:'run_complete',run_id:runId,thread_id:run.thread_id,status:run.status,result:run.result||'运行已中断，请核对后继续任务。',message_id:`recovered-${runId}`});return}
  for(const interaction of run.interactions||[])receive({...interaction.payload,revision:interaction.revision,draft:interaction.draft,run_id:runId,recovery:true})
 }catch(error){if(signal?.aborted)return;if((error as {permanent?:boolean}).permanent)throw error;}
 onConnection?.('reconnecting');await delay(Math.min(5000,250*2**Math.min(attempt++,5)),signal)
 }
}

export async function cancelRun(runId: string) {
  const response = await fetch(`/api/runs/${encodeURIComponent(runId)}/cancel`, { method: 'POST' })
  if (!response.ok) throw new Error('未能确认任务停止')
}

export async function resumeRun(runId: string, budgetTokens: number | null = null): Promise<string> {
  const response = await fetch(`/api/runs/${encodeURIComponent(runId)}/resume`, { method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({budget_tokens: budgetTokens}) })
  const result = await response.json()
  if (!response.ok) throw new Error(result.detail ?? '恢复失败')
  return result.run_id
}
