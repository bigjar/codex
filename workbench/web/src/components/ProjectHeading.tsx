import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Archive, ChevronDown, ChevronRight, Folder, FolderOpen, List, MessageCircle, MoreHorizontal, Pin, PinOff, Settings, SquarePen, X } from 'lucide-react'
import { projectApi, type Project } from './ProjectFiles'

type Props = {project: Project; count: number; sections: string[]; onMove?:(direction:number)=>void;collapsed: boolean; selected: boolean; busy: boolean; onToggle: () => void; onNew: () => void; onRemove: () => void; onChanged: () => Promise<void>; onArchived: () => void}
export function ProjectHeading({project, count, sections, onMove,collapsed, selected, busy, onToggle, onNew, onRemove, onChanged, onArchived}: Props) {
  const [popup, setPopup] = useState<{kind:'info'|'menu';x:number;y:number}|null>(null)
  const [submenu, setSubmenu] = useState(false)
  const [editing, setEditing] = useState(false)
  const [name, setName] = useState(project.name)
  const [description, setDescription] = useState(project.description || '')
  const [newSection, setNewSection] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const trigger = useRef<HTMLButtonElement>(null)
  const popupRef = useRef<HTMLDivElement>(null)
  const clearTimer = () => clearTimeout(timer.current)
  const hide = () => {clearTimer();setPopup(null);setSubmenu(false)}
  useEffect(()=>()=>clearTimeout(timer.current),[])
  useEffect(()=>{
    if(!popup && !editing)return
    const key=(e:KeyboardEvent)=>{if(e.key==='Escape'){hide();setEditing(false);trigger.current?.focus()}}
    const outside=(e:PointerEvent)=>{if(popup && !popupRef.current?.contains(e.target as Node) && !trigger.current?.contains(e.target as Node))hide()}
    const scroll=()=>hide()
    document.addEventListener('keydown',key);document.addEventListener('pointerdown',outside);window.addEventListener('resize',scroll)
    const list=trigger.current?.closest('.thread-list');list?.addEventListener('scroll',scroll)
    if(popup?.kind==='menu')popupRef.current?.querySelector<HTMLButtonElement>('button')?.focus()
    return()=>{document.removeEventListener('keydown',key);document.removeEventListener('pointerdown',outside);window.removeEventListener('resize',scroll);list?.removeEventListener('scroll',scroll)}
  },[popup,editing])
  const show = (kind:'info'|'menu', element:HTMLElement) => {
    clearTimer();setSubmenu(false)
    const rect=(kind==='info' ? element.closest('.project-heading') || element : element).getBoundingClientRect();const width=kind==='info'?350:212
    const top=kind==='info' && rect.right+width+16>window.innerWidth?rect.bottom+8:rect.top
    setPopup({kind,x:Math.max(8,Math.min(rect.right+8,window.innerWidth-width-8)),y:Math.max(8,Math.min(top,window.innerHeight-(kind==='info'?260:430)))})
  }
  const edit=()=>{hide();setName(project.name);setDescription(project.description||'');setError('');setEditing(true)}
  const act=async(fn:()=>Promise<unknown>)=>{setSaving(true);setError('');try{await fn();await onChanged();hide();setEditing(false)}catch(e){setError(String(e))}finally{setSaving(false)}}
  const patch=(values:object)=>act(()=>projectApi('/'+project.id,{method:'PATCH',headers:{'Content-Type':'application/json'},body:JSON.stringify(values)}))
  const archive=(restore:boolean)=>act(async()=>{await projectApi('/'+project.id+'/archive',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({restore})});onArchived()})
  const section=(value:string)=>void patch({section:value,pinned:false})
  const disabled=busy||saving
  return <>
    <div className={`project-heading ${popup?'project-heading--open':''}`} onMouseLeave={()=>{clearTimer();if(popup?.kind==='info')timer.current=setTimeout(hide,220)}} onContextMenu={e=>{e.preventDefault();show('menu',e.currentTarget)}}>
      <button className={selected?'selected':''} aria-expanded={!collapsed} aria-controls={`project-threads-${project.id}`} onClick={()=>{hide();onToggle()}} onMouseEnter={e=>{const target=e.currentTarget;clearTimer();if(popup?.kind!=='menu')timer.current=setTimeout(()=>show('info',target),450)}}>
        {collapsed?<ChevronRight size={14}/>:<ChevronDown size={14}/>} {collapsed?<Folder size={18}/>:<FolderOpen size={18}/>}<span>{project.name}</span>
      </button>
      <button ref={trigger} disabled={disabled} aria-label={`项目菜单 ${project.name}`} aria-haspopup="menu" aria-expanded={popup?.kind==='menu'} onMouseEnter={clearTimer} onClick={e=>{if(popup?.kind==='menu')hide();else show('menu',e.currentTarget)}} onContextMenu={e=>{e.preventDefault();e.stopPropagation();show('menu',e.currentTarget)}}><MoreHorizontal size={18}/></button>
      <button disabled={disabled} aria-label={`在 ${project.name} 新建任务`} title="新建任务" onMouseEnter={clearTimer} onClick={()=>{hide();onNew()}}><SquarePen size={17}/></button>
    </div>
    {popup && createPortal(<div ref={popupRef} className={`project-popover project-popover--${popup.kind}`} style={{left:popup.x,top:popup.y}} role={popup.kind==='menu'?'menu':'dialog'} aria-label={popup.kind==='menu'?`${project.name} 项目菜单`:`${project.name} 项目简介`} onMouseEnter={clearTimer} onMouseLeave={()=>{if(popup.kind==='info')timer.current=setTimeout(hide,220)}} onKeyDown={e=>{
      if(!['ArrowDown','ArrowUp','Home','End'].includes(e.key) || (e.target as HTMLElement).tagName==='INPUT')return
      const items=Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));const index=items.indexOf(document.activeElement as HTMLButtonElement)
      if(items.length){e.preventDefault();items[e.key==='Home'?0:e.key==='End'?items.length-1:(index+(e.key==='ArrowUp'?-1:1)+items.length)%items.length].focus()}
    }}>
      {popup.kind==='info'?<>
        <div className="project-info-title"><FolderOpen size={20}/><strong>{project.name}</strong>{project.pinned?<Pin size={16}/>:null}</div>
        <p><MessageCircle size={20}/><span>{count} 个任务{project.archived_count?` · ${project.archived_count} 个已归档`: ''}</span></p>
        {project.description?<p className="project-description">{project.description}</p>:null}
        <div className="project-menu-divider"/><p className="project-info-path"><Folder size={20}/><span>{project.path}</span></p><div className="project-menu-divider"/>
        <button disabled={disabled} onClick={edit}><Settings size={18}/>编辑项目</button>
      </>:<>
        <button role="menuitem" disabled={disabled} onClick={()=>void patch({pinned:!project.pinned})}>{project.pinned?<PinOff size={18}/>:<Pin size={18}/>} {project.pinned?'取消置顶':'置顶'}</button>
        <button role="menuitem" disabled={disabled} onClick={edit}><Settings size={18}/>编辑</button><div className="project-menu-divider"/>
        {onMove?<><button role="menuitem" disabled={disabled} onClick={()=>{hide();onMove(-1)}}>上移项目</button><button role="menuitem" disabled={disabled} onClick={()=>{hide();onMove(1)}}>下移项目</button></>:null}
        <button role="menuitem" disabled={disabled} aria-expanded={submenu} onClick={()=>setSubmenu(v=>!v)}><List size={18}/>分区<ChevronRight size={16}/></button>
        {submenu?<div className="project-section-menu"><button role="menuitem" onClick={()=>section('')}>项目{!project.section?' ✓':''}</button>{sections.map(value=><button role="menuitem" key={value} onClick={()=>section(value)}>{value}{project.section===value?' ✓':''}</button>)}<label>新建分区<input maxLength={60} value={newSection} onChange={e=>setNewSection(e.target.value)}/></label><button disabled={disabled||!newSection.trim()} onClick={()=>section(newSection.trim())}>创建并移入</button></div>:null}
        <button role="menuitem" disabled={disabled||!project.available} onClick={()=>void act(()=>projectApi('/'+project.id+'/reveal',{method:'POST'}))}><FolderOpen size={18}/>在 Finder 中显示</button><div className="project-menu-divider"/>
        <button role="menuitem" disabled={disabled||count===0} onClick={()=>void archive(false)}><Archive size={18}/>归档聊天</button>
        {!!project.archived_count&&<button role="menuitem" disabled={disabled} onClick={()=>void archive(true)}><Archive size={18}/>恢复已归档聊天</button>}
        <div className="project-menu-divider"/><button role="menuitem" disabled={disabled} onClick={()=>{hide();onRemove()}}><X size={18}/>移除项目</button>
      </>}{error?<p role="alert">{error}</p>:null}
    </div>,document.body)}
    {editing&&createPortal(<div className="project-overlay" onClick={e=>{if(e.target===e.currentTarget&&!saving)setEditing(false)}}><form className="project-dialog" role="dialog" aria-modal="true" aria-label="编辑项目" onSubmit={e=>{e.preventDefault();void patch({name,description})}}>
      <h2>编辑项目</h2><label>项目名称<input autoFocus value={name} maxLength={100} onChange={e=>setName(e.target.value)}/></label>
      <label>项目简介<textarea value={description} maxLength={1000} onChange={e=>setDescription(e.target.value)} placeholder="描述这个项目的用途"/></label><p className="project-info-path">{project.path}</p><small>修改显示信息不会移动文件夹或改变任务目录。</small>
      {error?<p role="alert">{error}</p>:null}<div className="project-actions"><button type="button" disabled={saving} onClick={()=>setEditing(false)}>取消</button><button disabled={saving||!name.trim()}>保存</button></div>
    </form></div>,document.body)}
  </>
}
