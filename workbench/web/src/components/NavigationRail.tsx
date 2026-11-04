import { CalendarClock, Home, Package } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { ReferenceSettingsIcon } from './LocalMemory'
import { createPortal } from 'react-dom'

type Props = {
  unreadNotices?:number
  active: 'projects' | 'plugins' | 'skills' | 'scheduled' | 'settings'
  onProjects: () => void
  onManagement: (view: 'plugins' | 'skills' | 'scheduled') => void
  onSettings: () => void
}

// Modern compact profile menu → Settings → general-settings. No account rows
// are fabricated for the local custom-provider host. See P3 REA evidence.
export function NavigationRail({unreadNotices=0,active, onProjects, onManagement, onSettings}: Props) {
  const [menu,setMenu]=useState(false),trigger=useRef<HTMLButtonElement>(null),content=useRef<HTMLDivElement>(null)
  const rect=menu?trigger.current?.getBoundingClientRect():null
  useEffect(()=>{if(!menu)return;content.current?.querySelector<HTMLButtonElement>('button')?.focus();const close=(event:PointerEvent)=>{if(!content.current?.contains(event.target as Node)&&!trigger.current?.contains(event.target as Node))setMenu(false)};document.addEventListener('pointerdown',close);return()=>document.removeEventListener('pointerdown',close)},[menu])
  return <aside className="navigation-rail" aria-label="应用导航">
    <div className="navigation-rail-destinations">
      <nav aria-label="项目导航"><button aria-label="首页" title="首页" aria-current={active === 'projects' ? 'page' : undefined} onClick={onProjects}><Home size={20}/></button></nav>
      <nav aria-label="任务管理"><button aria-label="任务" title="任务" aria-current={active === 'scheduled' ? 'page' : undefined} onClick={() => onManagement('scheduled')}><CalendarClock size={20}/>{unreadNotices?<span className="schedule-notice-badge" aria-label={`${unreadNotices}条计划通知`}>{unreadNotices}</span>:null}</button></nav>
      <nav aria-label="扩展管理"><button aria-label="插件" title="插件" aria-current={active === 'plugins' || active === 'skills' ? 'page' : undefined} onClick={() => onManagement('plugins')}><Package size={20}/></button></nav>
    </div>
    <button ref={trigger} aria-label="打开个人资料菜单" title="设置" aria-haspopup="menu" aria-expanded={menu} onClick={()=>setMenu(value=>!value)}><ReferenceSettingsIcon size={20}/></button>
    {menu&&rect?createPortal(<div ref={content} className="profile-settings-menu" role="menu" aria-label="个人资料" style={{left:rect.right+4,bottom:Math.max(4,window.innerHeight-rect.bottom+4)}} onKeyDown={event=>{if(event.key==='Escape'){event.preventDefault();setMenu(false);trigger.current?.focus()}if(event.key==='Tab')setMenu(false)}}><button role="menuitem" onClick={()=>{setMenu(false);onSettings()}}><ReferenceSettingsIcon size={16}/>设置</button></div>,document.body):null}
  </aside>
}
