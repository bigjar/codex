import { useState } from 'react'
import { SquarePen, PanelLeftClose, Plus, Search } from 'lucide-react'
import { ThreadRow } from './ThreadRow'
import { ProjectHeading } from './ProjectHeading'
import type { Project } from './ProjectFiles'
import type { Thread } from '../types'
import { BrandMark } from './BrandMark'

type SidebarProps = {
  projects: Project[]
  projectId: string
  busy: boolean
  onProject: (id: string) => void
  onOpenProject: () => void
  onCloseProject: (id: string) => void
  onProjectsChanged: () => Promise<void>
  onArchived: (id: string) => void
  onThreadArchived: (id: string) => void
  threads: Thread[]
  activeId: string | null
  onSelect: (id: string) => void
  onNew: () => void
  collapsed: boolean
  onCollapse: () => void
}

export function Sidebar({
  projects, projectId, busy, onProject, onOpenProject, onCloseProject, onProjectsChanged, onArchived, onThreadArchived,
  threads,
  activeId,
  onSelect,
  onNew,
  collapsed,
  onCollapse,
}: SidebarProps) {
  const [searchOpen, setSearchOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [showAll, setShowAll] = useState<Set<string>>(()=>new Set())
  const [collapsedProjects, setCollapsedProjects] = useState<Set<string>>(() => new Set())
  const toggleProject = (id: string) => setCollapsedProjects(current => {
    const next = new Set(current)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    return next
  })
  if (collapsed) {
    return (
      <button className="sidebar-peek icon-button" onClick={onCollapse} aria-label="展开侧边栏">
        <BrandMark small />
      </button>
    )
  }

  const visibleThreads = threads.filter(t=>!t.archived)
  const groups = [...projects.filter(p=>!p.closed).reverse().sort((a,b)=>Number(!!b.pinned)-Number(!!a.pinned) || (a.pinned?'':a.section||'项目').localeCompare(b.pinned?'':b.section||'项目')).map(p=>p.id), ...new Set(threads.map(t=>t.workspace_id || 'default').filter(id=>!projects.some(p=>p.id===id)))]
  return (
    <aside className="sidebar">
      <div className="sidebar-header">
        <div className="workspace-switcher">
          <span>NEXUS · 星枢</span>
        </div>
        <div className="sidebar-actions">
          <button className="icon-button" aria-label="搜索" onClick={()=>setSearchOpen(v=>!v)}><Search size={16} /></button>
          <button className="icon-button" onClick={onCollapse} aria-label="收起侧边栏"><PanelLeftClose size={16} /></button>
        </div>
      </div>

      <button className="new-thread" disabled={busy} onClick={onNew}>
        <SquarePen size={19} />
        <span>新任务</span>
      </button>

      {searchOpen ? <div className="sidebar-search"><input aria-label="搜索会话" autoFocus placeholder="搜索会话…" value={query} onChange={e=>setQuery(e.target.value)} /><button className="icon-button" aria-label="清除搜索" onClick={()=>{setQuery('');setSearchOpen(false)}}>×</button></div> : null}
      <div className="sidebar-section-label"><span>工作区</span><button className="icon-button" disabled={busy} title="打开项目文件夹" aria-label="打开项目文件夹" onClick={onOpenProject}><Plus size={17} /></button></div>

      <div className="thread-list">
        {groups.map((group, index) => {
          const project=projects.find(p=>p.id===group) || {id:group,name:group,path:'',closed:false,available:false}
          const section=project.pinned?'置顶':project.section || '项目'
          const previous=projects.find(p=>p.id===groups[index-1])
          const previousSection=previous?.pinned?'置顶':previous?.section || '项目'
          return (
          <section key={group}>
            {(index===0 || section!==previousSection)?<h2 className="project-group-label">{section}</h2>:null}
            <ProjectHeading project={project} count={visibleThreads.filter(t=>(t.workspace_id||'default')===group).length} sections={[...new Set(projects.map(p=>p.section).filter((s):s is string=>!!s))]} collapsed={collapsedProjects.has(group)} selected={projectId===group} busy={busy} onToggle={()=>toggleProject(group)} onNew={()=>{setCollapsedProjects(current=>{const next=new Set(current);next.delete(group);return next});onProject(group)}} onRemove={()=>onCloseProject(group)} onChanged={onProjectsChanged} onArchived={()=>onArchived(group)} />
            <div id={`project-threads-${group}`} hidden={collapsedProjects.has(group)}>
            {visibleThreads.filter(thread=>(thread.workspace_id||'default')===group && thread.title.toLowerCase().includes(query.toLowerCase())).sort((a,b)=>Number(!!b.pinned)-Number(!!a.pinned)).slice(0,query||showAll.has(group)?undefined:Math.max(5,visibleThreads.filter(t=>(t.workspace_id||'default')===group&&t.pinned).length)).map(thread=><ThreadRow key={thread.id} thread={thread} projectName={project.name} active={activeId===thread.id} busy={busy} onSelect={()=>onSelect(thread.id)} onChanged={onProjectsChanged} onArchived={()=>onThreadArchived(thread.id)}/>)}
            {!query && visibleThreads.filter(t=>(t.workspace_id || 'default')===group).length>5 ? <button className="show-project-threads" onClick={()=>setShowAll(current=>{const next=new Set(current);if(next.has(group))next.delete(group);else next.add(group);return next})}>{showAll.has(group)?'收起显示':'展开显示'}</button>:null}
            {threads.some(t=>(t.workspace_id||'default')===group&&t.archived)?<details className="archived-thread-list"><summary>已归档聊天 · {threads.filter(t=>(t.workspace_id||'default')===group&&t.archived).length}</summary>{threads.filter(t=>(t.workspace_id||'default')===group&&t.archived&&t.title.toLowerCase().includes(query.toLowerCase())).map(thread=><ThreadRow key={thread.id} thread={thread} projectName={project.name} active={activeId===thread.id} busy={busy} onSelect={()=>onSelect(thread.id)} onChanged={onProjectsChanged} onArchived={()=>onThreadArchived(thread.id)}/>)}</details>:null}
            </div>
          </section>
        )})}
      </div>

      <div className="profile"><span className="profile-status" /><span>本地工作台</span></div>
    </aside>
  )
}
