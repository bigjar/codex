import {createContext,useContext,useState} from 'react'
import {ChevronRight,Download,File,FileDiff} from 'lucide-react'
import type {FileDelivery as Delivery} from '../types'
import type {FileReference} from '../lib/file-reference'
import type {DevScope} from '../lib/developer'
import {DeliveryCheckList,fileStatus,useDeliveryChecks} from './DeliveryChecks'
import '../file-delivery.css'

export const FileDeliveryContext=createContext<{open:(file:FileReference)=>void;files:Delivery['files'];disabled:boolean}|null>(null)
const sizeLabel=(bytes:number)=>bytes<1024?`${bytes} B`:bytes<1024*1024?`${(bytes/1024).toFixed(1)} KB`:`${(bytes/(1024*1024)).toFixed(1)} MB`

export function FileDelivery({delivery,scope,runId,hasChecks}:{delivery?:Delivery|null;scope?:DevScope;runId?:string;hasChecks?:boolean}){
  const context=useContext(FileDeliveryContext),[expanded,setExpanded]=useState(false),[allChanges,setAllChanges]=useState(false)
  const showCard=!!context&&!!delivery&&(delivery.files.length>0||delivery.changes.length>0||!!hasChecks||!!delivery.verification)
  const owner=showCard&&scope?.threadId&&(!delivery.project_id||delivery.project_id===scope.projectId)&&(!runId||!delivery.run_id||runId===delivery.run_id)?delivery.run_id??runId:undefined
  const {card,receipt,error,busy,load}=useDeliveryChecks(scope,owner)
  if(!delivery||!context||!showCard)return null
  const files=expanded?delivery.files:delivery.files.slice(0,3)
  const evidence=new Map(receipt?.files.filter(file=>file.role==='output').map(file=>[file.path,file]))
  const textChanges=delivery.changes.filter(change=>change.diff!==undefined)
  const added=textChanges.reduce((n,f)=>n+(f.additions||0),0),removed=textChanges.reduce((n,f)=>n+(f.deletions||0),0)
  return <div ref={card} className="chat-file-delivery">
    {delivery.files.length?<section aria-label="本轮交付文件" className="delivery-files"><header><File size={17}/><strong>交付文件 · {delivery.files.length}</strong></header><ul>{files.map(file=>{
      const item=evidence.get(file.path)
      const digest=item?.status==='verified'?item.verified_sha256:undefined
      return <li key={file.path}>
      <button type="button" className="delivery-file-open" disabled={context.disabled} title={file.path} onClick={()=>context.open({path:file.path})}><File size={17}/><span><strong>{file.name}</strong><small>{file.path} · {sizeLabel(file.size)}</small></span></button>
      <div className="delivery-file-status" data-status={item?.status}>
        <span>{item?fileStatus[item.status]:error?'验收状态未知':receipt||!owner?'缺少版本验证':'待核对版本'}</span>
        {digest?<button type="button" className="delivery-check-action" aria-label={`打开 ${file.name} 的已验证版本`} disabled={context.disabled||!!busy} onClick={()=>context.open({path:file.path,verifiedSha256:digest})}>查看已验证版本</button>:null}
      </div>
      <button type="button" className="delivery-file-download" aria-label={`下载 ${file.name}`} disabled={context.disabled} onClick={()=>context.open({path:file.path,download:true,verifiedSha256:digest})}><Download size={16}/></button>
    </li>})}</ul>{delivery.files.length>3?<button type="button" className="delivery-more" onClick={()=>setExpanded(!expanded)}>{expanded?'收起':`再显示 ${delivery.files.length-3} 个文件`}</button>:null}</section>:null}
    {owner?<DeliveryCheckList receipt={receipt} error={error} busy={busy} load={load} disabled={context.disabled}/>:null}
    {delivery.changes.length?<details open className="delivery-changes" aria-label="本轮文件变更"><summary>
      <span className="delivery-change-icon"><FileDiff size={18}/></span>
      <span className="delivery-change-title"><strong>已编辑 {delivery.changes.length} 个文件</strong>
      {textChanges.length?<span><b className="delivery-added">+{added}</b> <b className="delivery-removed">−{removed}</b></span>:null}</span>
      <span className="delivery-change-toggle">查看变更</span>
    </summary>
      {(allChanges?delivery.changes:delivery.changes.slice(0,3)).map(change=><article key={change.path}><details className="delivery-change-file"><summary><span title={change.path}>{change.path}</span>{change.diff!==undefined?<span className="delivery-change-counts"><b className="delivery-added">+{change.additions??0}</b> <b className="delivery-removed">−{change.deletions??0}</b></span>:null}<ChevronRight size={14}/></summary><div className="delivery-change-content"><header><button type="button" disabled={context.disabled||change.kind==='deleted'} onClick={()=>context.open({path:change.path})}>打开 {change.path}</button><small>{change.kind==='deleted'?'已删除':change.kind==='created'?'新增':'修改'}</small></header>
        {change.diff!==undefined?<pre aria-label={`${change.path} 本轮差异`}>{change.diff}</pre>:<p>二进制文件或内容超出差异保存范围。</p>}
      </div></details>
      </article>)}
      {delivery.changes.length>3?<button type="button" className="delivery-more" onClick={()=>setAllChanges(!allChanges)}>{allChanges?'收起变更列表':`再显示 ${delivery.changes.length-3} 个变更文件`}</button>:null}
    </details>:null}
    {delivery.limited?<p className="delivery-notice">{delivery.notice||'文件扫描或清单达到上限，以上仅为已核验的部分结果。'}</p>:null}
  </div>
}
