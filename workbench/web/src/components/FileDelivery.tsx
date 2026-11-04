import {createContext,useContext,useState} from 'react'
import {ChevronRight,Download,File,FileDiff} from 'lucide-react'
import type {FileDelivery as Delivery} from '../types'
import type {FileReference} from '../lib/file-reference'
import '../file-delivery.css'

export const FileDeliveryContext=createContext<{open:(file:FileReference)=>void;files:Delivery['files'];disabled:boolean}|null>(null)
const sizeLabel=(bytes:number)=>bytes<1024?`${bytes} B`:bytes<1024*1024?`${(bytes/1024).toFixed(1)} KB`:`${(bytes/(1024*1024)).toFixed(1)} MB`

export function FileDelivery({delivery}:{delivery?:Delivery|null}){
  const context=useContext(FileDeliveryContext),[expanded,setExpanded]=useState(false),[allChanges,setAllChanges]=useState(false)
  if(!delivery||!context||!delivery.files.length&&!delivery.changes.length)return null
  const files=expanded?delivery.files:delivery.files.slice(0,3)
  const textChanges=delivery.changes.filter(change=>change.diff!==undefined)
  const added=textChanges.reduce((n,f)=>n+(f.additions||0),0),removed=textChanges.reduce((n,f)=>n+(f.deletions||0),0)
  return <div className="chat-file-delivery">
    {delivery.files.length?<section aria-label="本轮交付文件" className="delivery-files"><header><File size={17}/><strong>交付文件 · {delivery.files.length}</strong></header><ul>{files.map(file=><li key={file.path}>
      <button type="button" className="delivery-file-open" disabled={context.disabled} title={file.path} onClick={()=>context.open({path:file.path})}><File size={17}/><span><strong>{file.name}</strong><small>{file.path} · {sizeLabel(file.size)}</small></span></button>
      <button type="button" className="delivery-file-download" aria-label={`下载 ${file.name}`} disabled={context.disabled} onClick={()=>context.open({path:file.path,download:true})}><Download size={16}/></button>
    </li>)}</ul>{delivery.files.length>3?<button type="button" className="delivery-more" onClick={()=>setExpanded(!expanded)}>{expanded?'收起':`再显示 ${delivery.files.length-3} 个文件`}</button>:null}</section>:null}
    {delivery.changes.length?<details className="delivery-changes" aria-label="本轮文件变更"><summary><FileDiff size={17}/><strong>查看本轮变更 · {delivery.changes.length} 个文件</strong>{textChanges.length?<span><b className="delivery-added">+{added}</b> <b className="delivery-removed">−{removed}</b></span>:null}</summary>
      {(allChanges?delivery.changes:delivery.changes.slice(0,3)).map(change=><article key={change.path}><details className="delivery-change-file"><summary><span title={change.path}>{change.path}</span>{change.diff!==undefined?<span className="delivery-change-counts"><b className="delivery-added">+{change.additions??0}</b> <b className="delivery-removed">−{change.deletions??0}</b></span>:null}<ChevronRight size={14}/></summary><div className="delivery-change-content"><header><button type="button" disabled={context.disabled||change.kind==='deleted'} onClick={()=>context.open({path:change.path})}>打开 {change.path}</button><small>{change.kind==='deleted'?'已删除':change.kind==='created'?'新增':'修改'}</small></header>
        {change.diff!==undefined?<pre aria-label={`${change.path} 本轮差异`}>{change.diff}</pre>:<p>二进制文件或内容超出差异保存范围。</p>}
      </div></details>
      </article>)}
      {delivery.changes.length>3?<button type="button" className="delivery-more" onClick={()=>setAllChanges(!allChanges)}>{allChanges?'收起变更列表':`再显示 ${delivery.changes.length-3} 个变更文件`}</button>:null}
    </details>:null}
    {delivery.limited?<p className="delivery-notice">{delivery.notice||'文件扫描或清单达到上限，以上仅为已核验的部分结果。'}</p>:null}
  </div>
}
