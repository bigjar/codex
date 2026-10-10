import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Archive, ArchiveRestore, Folder, Monitor, Pin, PinOff } from 'lucide-react'
import type { Thread } from '../types'

type Props = {thread: Thread; projectName: string; active: boolean; busy: boolean; onSelect: () => void; onChanged: () => Promise<void>; onArchived: () => void}
export function ThreadRow({thread,projectName,active,busy,onSelect,onChanged,onArchived}: Props) {
  const [position,setPosition]=useState<{x:number;y:number}|null>(null)
  const [saving,setSaving]=useState(false)
  const [error,setError]=useState('')
  const timer=useRef<ReturnType<typeof setTimeout>|undefined>(undefined)
  const row=useRef<HTMLDivElement>(null)
  const hide=()=>{clearTimeout(timer.current);setPosition(null)}
  useEffect(()=>()=>clearTimeout(timer.current),[])
  useEffect(()=>{
    if(!position)return
    const dismiss=()=>hide()
    const key=(e:KeyboardEvent)=>{if(e.key==='Escape')hide()}
    window.addEventListener('resize',dismiss);document.addEventListener('keydown',key)
    const list=row.current?.closest('.thread-list');list?.addEventListener('scroll',dismiss)
    return()=>{window.removeEventListener('resize',dismiss);document.removeEventListener('keydown',key);list?.removeEventListener('scroll',dismiss)}
  },[position])
  const show=()=>{
    clearTimeout(timer.current)
    timer.current=setTimeout(()=>{const rect=row.current?.getBoundingClientRect();if(!rect)return
      const width=Math.min(340,window.innerWidth-16)
      setPosition({x:Math.max(8,Math.min(rect.right+8,window.innerWidth-width-8)),y:Math.max(8,Math.min(rect.right+width+16>window.innerWidth?rect.bottom+6:rect.top,window.innerHeight-130))})
    },400)
  }
  const update=async(values:{pinned?:boolean;archived?:boolean})=>{
    hide();setSaving(true);setError('')
    try {const r=await fetch('/api/runtime/threads/'+encodeURIComponent(thread.id),{method:'PATCH',headers:{'Content-Type':'application/json'},body:JSON.stringify(values)});const data=await r.json();if(!r.ok)throw Error(data.detail || '操作失败');await onChanged();if(values.archived)onArchived()}
    catch(e){setError(String(e))}finally{setSaving(false)}
  }
  return <>
    <div ref={row} className={`thread-item ${active?'thread-item--active':''}`} onMouseLeave={hide}>
      <button className={`thread-row ${active?'thread-row--active':''}`} disabled={busy||saving} onClick={()=>{hide();onSelect()}} onMouseEnter={show} onFocus={show} onBlur={hide}><span>{thread.title}</span></button>
      <div className="thread-item-actions" onMouseEnter={hide}>
        <button className={thread.pinned?'thread-pin--set':''} disabled={busy||saving} aria-label={`${thread.pinned?'取消置顶聊天':'置顶聊天'} ${thread.title}`} title={thread.pinned?'取消置顶聊天':'置顶聊天'} onClick={()=>void update({pinned:!thread.pinned})}>{thread.pinned?<PinOff size={15}/>:<Pin size={15}/>}</button>
        <button disabled={busy||saving} aria-label={`${thread.archived?'恢复聊天':'归档聊天'} ${thread.title}`} title={thread.archived?'恢复聊天':'归档聊天'} onClick={()=>void update({archived:!thread.archived})}>{thread.archived?<ArchiveRestore size={15}/>:<Archive size={15}/>}</button>
      </div>
      {thread.pinned?<Pin size={11} className="thread-pin-indicator" aria-label="已置顶"/>:null}
    </div>
    {error?<p className="thread-action-error" role="alert">{error}</p>:null}
    {position&&createPortal(<div className="thread-info-card" role="tooltip" style={{left:position.x,top:position.y}}>
      <div className="thread-info-heading"><strong>{thread.title}</strong><Monitor size={14}/><time title={thread.updated_at}>{thread.time}</time></div>
      <p><Folder size={16}/><span>{projectName}</span>{thread.pinned?<Pin size={13}/>:null}{thread.archived?<small>已归档</small>:null}</p>
    </div>,document.body)}
  </>
}
