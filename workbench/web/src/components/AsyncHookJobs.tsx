import {useState} from 'react'
import type {RunEvent} from '../types'
const labels:Record<string,string>={scheduled:'等待处理',running:'进行中',completed:'已完成',cancelled:'已取消',timed_out:'已超时',budget_exhausted:'预算已用完',revoked:'授权已撤销',interrupted:'已中断',failed:'失败'}
export function AsyncHookJobs({events,running}:{events:RunEvent[];running:boolean}){
 const[busy,setBusy]=useState<string|null>(null),[error,setError]=useState(''),[prepared,setPrepared]=useState<Set<string>>(()=>new Set())
 const jobs=new Map<string,RunEvent>();for(const event of events)if(event.kind==='plugin_hook_async'&&event.hook_job_id)jobs.set(event.hook_job_id,event)
 if(!jobs.size)return null
 async function cancel(event:RunEvent){setBusy(event.hook_job_id!);setError('');try{const response=await fetch(`/api/runs/${encodeURIComponent(event.run_id!)}/hook-jobs/${encodeURIComponent(event.hook_job_id!)}/cancel`,{method:'POST'});if(!response.ok)throw Error(await response.text())}catch(e){setError(String(e))}finally{setBusy(null)}}
 async function useResult(event:RunEvent){setBusy(event.hook_job_id!);setError('');try{const response=await fetch(`/api/runs/${encodeURIComponent(event.run_id!)}/hook-jobs/${encodeURIComponent(event.hook_job_id!)}/context`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({reviewed:true})});const result=await response.json();if(!response.ok)throw Error(result.detail||'结果无法加入上下文');setPrepared(all=>new Set([...all,event.hook_job_id!]));}catch(e){setError(String(e))}finally{setBusy(null)}}
 return <section aria-label="后台插件检查" className="async-hook-jobs"><strong>后台插件检查</strong>{[...jobs.values()].map(event=>{const active=['scheduled','running'].includes(event.status??''),status=active&&!running?'interrupted':event.status??'interrupted';return <article key={event.hook_job_id}><details><summary>{event.plugin_name} · {event.event_name} · {labels[status]??status}</summary><pre>{JSON.stringify(event.receipt??event,null,2)}</pre></details>{!running&&['completed','failed'].includes(status)&&(!(event.receipt&&typeof event.receipt==='object'&&'outcome_unknown' in event.receipt)||event.receipt.outcome_unknown!==true)?<button disabled={busy!==null||prepared.has(event.hook_job_id!)} onClick={()=>void useResult(event)}>{prepared.has(event.hook_job_id!)?'已安排下一轮使用':'审核后用于下一轮'}</button>:null}{active&&running?<button disabled={busy!==null} onClick={()=>void cancel(event)} aria-label={`取消后台检查 ${event.plugin_name}`}>取消后台检查</button>:null}</article>})}{error?<p role="alert">{error}</p>:null}</section>
}

export function ModelHookJobs({events,running}:{events:RunEvent[];running:boolean}){
 const jobs=new Map<string,RunEvent>();for(const event of events)if(event.kind==='plugin_hook_model'&&event.evaluation_id)jobs.set(event.evaluation_id,event)
 if(!jobs.size)return null
 return <section aria-label="插件模型检查" className="async-hook-jobs"><strong>插件模型检查</strong>{[...jobs.values()].map(event=>{const status=!running&&['pending','running'].includes(event.status??'')?'interrupted':event.status??'interrupted';return <details key={event.evaluation_id}><summary>{event.handler_type==='agent'?'只读 Agent 检查':'Prompt 检查'} · {event.event_name} · {status==='pending'?'等待审批':status==='denied'?'已拒绝':labels[status]??status}</summary><pre>{JSON.stringify(event.receipt??event,null,2)}</pre></details>})}</section>
}
