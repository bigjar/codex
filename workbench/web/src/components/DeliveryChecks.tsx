import {useCallback,useEffect,useRef,useState} from 'react'
import {devApi,devBody,type DevScope} from '../lib/developer'
import type {DeliveryChecks} from '../types'

type Check = DeliveryChecks['checks'][number]
export const fileStatus = {
  verified:'当前版本已验证', failed:'检查未通过', changed:'文件已变化', unverified:'缺少版本验证', unavailable:'文件不可用',
}
const toolLabel = {artifact_open:'打开文件检查',run_command:'命令检查',file_equals:'文件内容比对'}
const checkLabel = {passed:'通过',failed:'未通过',unknown:'缺少结果'}

export function useDeliveryChecks(scope:DevScope|undefined,runId:string|undefined) {
  const [receipt,setReceipt]=useState<DeliveryChecks|null>(null)
  const [busy,setBusy]=useState<string|null>(null), [error,setError]=useState('')
  const request=useRef<AbortController|null>(null)
  const projectId=scope?.projectId,threadId=scope?.threadId
  const load=useCallback(async(check?:Check)=>{
    if(!projectId||!threadId||!runId||request.current||check&&!check.retryable)return
    const controller=new AbortController(),owner={projectId,threadId}
    request.current=controller
    setBusy(check?.id??'loading')
    setError('')
    try {
      const result:DeliveryChecks=check
        ? await devApi(owner,'delivery-checks/retry',{...devBody(owner,{run_id:runId,check_id:check.id}),signal:controller.signal})
        : await devApi(owner,'delivery-checks',{signal:controller.signal},{run_id:runId})
      if(result.run_id!==runId||!Array.isArray(result.files)||!Array.isArray(result.checks))throw Error('验收记录与本次任务不匹配。')
      if(!controller.signal.aborted)setReceipt(result)
    }catch(caught){
      if(!controller.signal.aborted){
        setError(caught instanceof Error?caught.message:String(caught))
        setReceipt(null)
      }
    }finally{
      if(request.current===controller){request.current=null;setBusy(null)}
    }
  },[projectId,threadId,runId])
  const card=useRef<HTMLDivElement>(null)
  useEffect(()=>{
    const node=card.current
    if(!node||!projectId||!threadId||!runId)return
    const observer=new IntersectionObserver(entries=>{
      if(entries.some(entry=>entry.isIntersecting)){observer.disconnect();void load()}
    },{rootMargin:'160px'})
    observer.observe(node)
    return ()=>{observer.disconnect();request.current?.abort();request.current=null}
  },[projectId,threadId,runId,load])
  return {card,receipt,error,busy,load}
}

export function DeliveryCheckList({receipt,error,busy,load,disabled}:{receipt:DeliveryChecks|null;error:string;busy:string|null;load:(check?:Check)=>Promise<void>;disabled:boolean}){
  const files=new Map(receipt?.files.map(file=>[file.path,file]))
  const checks=receipt?.checks??[]
  const blockers=receipt?.blockers??[]
  const unresolved=checks.filter(check=>check.status!=='passed')
  const passed=checks.filter(check=>check.status==='passed')
  function row(check:Check){
    const file=files.get(check.path)
    const role=file?.role==='output'?'交付文件':file?.role==='input'?'输入文件':'检查对象'
    return <li key={check.id}>
      <div className="delivery-check-title"><strong>{toolLabel[check.tool]}</strong><span data-status={check.status}>{check.rechecked?'重验':''}{checkLabel[check.status]}</span></div>
      <div className="delivery-check-path">{role} · {check.path}</div>
      {file?.role==='input'&&(file.status==='changed'||file.status==='unavailable')?<small>{fileStatus[file.status]}</small>:null}
      {check.reason?<p>{check.reason}</p>:null}
      {check.status!=='passed'&&check.retryable&&file?.role==='input'?<small>请核对这项要求是否适用于输入原件。重验会读取当前文件。</small>:null}
      {check.status!=='passed'&&!check.retryable?<small>请在任务记录中查看检查详情，核对后重新执行。</small>:null}
      {check.retryable?<button type="button" className="delivery-check-action" disabled={disabled||!!busy} aria-label={`重新验证 ${check.path} 的${toolLabel[check.tool]}`} onClick={()=>void load(check)}>{busy===check.id?'正在重验…':'重新验证此项'}</button>:null}
    </li>
  }
  return <section className="delivery-acceptance" aria-label="文件验收">
    <header><strong>文件验收</strong><button type="button" disabled={!!busy} onClick={()=>void load()}>刷新验收记录</button></header>
    <div aria-live="polite">
      {error?<p role="alert">无法确认最新验收结果。{error}</p>:null}
      {busy==='loading'?<p>正在核对文件版本…</p>:null}
      {receipt&&!checks.length&&!blockers.length?<p>本次任务没有保存可核对的检查条目。</p>:null}
      {blockers.length>0&&<section className="delivery-operation-blockers" aria-label="仍需处理的任务操作">
        <h4>仍需处理的任务操作 · {blockers.length}</h4>
        <ul>{blockers.map(blocker=><li key={blocker.id}>
          <strong>{blocker.tool==='run_command'?'执行命令':blocker.tool}</strong>
          <p>{blocker.reason}</p>
        </li>)}</ul>
      </section>}
      {unresolved.length?<ul>{unresolved.map(row)}</ul>:null}
      {passed.length?<details><summary>通过的检查 · {passed.length}</summary><ul>{passed.map(row)}</ul></details>:null}
    </div>
  </section>
}
