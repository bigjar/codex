import { Fragment, useEffect, useRef, useState } from 'react'
import { BookOpen, ChevronDown, Ellipsis, Package, SquarePen, Plus, Search } from 'lucide-react'
import { ThreadRow } from './ThreadRow'
import { ProjectHeading } from './ProjectHeading'
import type { Project } from './ProjectFiles'
import type { Thread } from '../types'
import {emptySidebar,manualOrder,sidebarApi,type SidebarPreferences} from '../lib/sidebar'
import '../sidebar-alignment.css'
import {ActionMenu,DialogSurface} from './InteractionSurface'
import {useThreadActions} from './ThreadActions'

type SidebarProps = {
  managementView: 'plugins' | 'skills' | 'scheduled' | null
  onManagement: (view: 'plugins' | 'skills') => void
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
  onNewProjectless?:()=>void
  collapsed: boolean
  onCollapse: () => void
}

export function Sidebar({managementView, onManagement, projects, projectId, busy, onProject, onOpenProject, onCloseProject, onProjectsChanged, onArchived, onThreadArchived, threads, activeId, onSelect, onNew,onNewProjectless, collapsed, onCollapse}: SidebarProps) {
  const [searchOpen, setSearchOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [organizeOpen,setOrganizeOpen]=useState(false)
  const searchInput=useRef<HTMLInputElement>(null),searchTrigger=useRef<HTMLButtonElement>(null)
  useEffect(()=>{const search=()=>{if(collapsed)onCollapse();setSearchOpen(true);requestAnimationFrame(()=>{searchInput.current?.focus();searchInput.current?.select()})};window.addEventListener('nexus:search-chats',search);return()=>window.removeEventListener('nexus:search-chats',search)},[collapsed,onCollapse])
  const [preferences,setPreferences]=useState<SidebarPreferences>(emptySidebar)
  const [preferenceBusy,setPreferenceBusy]=useState(false),[preferenceError,setPreferenceError]=useState('')
  const [searchMatches,setSearchMatches]=useState<Map<string,string>|null>(null),[searchStatus,setSearchStatus]=useState('')
  const [newSection,setNewSection]=useState('')
  const [sectionEdit,setSectionEdit]=useState<{from:string;to:string}|null>(null)
  const threadActions=useThreadActions({threads,projects,preferences,activeId,busy,onSelect,onRemoved:onThreadArchived,onChanged:onProjectsChanged,onRefreshPreferences:async()=>setPreferences(await sidebarApi()),onPreferences:async patch=>{
    try{setPreferences(await sidebarApi({...preferences,...patch}))}catch(error){void sidebarApi().then(setPreferences).catch(()=>{});throw error}
  }})
  useEffect(()=>{let live=true;void sidebarApi().then(value=>{if(live)setPreferences(value)}).catch(error=>{if(live)setPreferenceError(String(error))});return()=>{live=false}},[])
  useEffect(()=>{const q=query.trim();setSearchMatches(null);setSearchStatus('');if(!q||!searchOpen)return;const controller=new AbortController();const timer=setTimeout(()=>{setSearchStatus('正在搜索正文…');void fetch(`/api/threads/search?q=${encodeURIComponent(q)}&limit=50`,{signal:controller.signal}).then(async response=>{const value=await response.json();if(!response.ok)throw Error(value.detail||'正文搜索失败');if(!Array.isArray(value.matches))throw Error('搜索响应无效');if(!controller.signal.aborted){setSearchMatches(new Map(value.matches.map((item:{thread_id:string;snippet:string})=>[item.thread_id,item.snippet])));setSearchStatus(value.truncated?'显示前 50 个匹配，请缩小搜索范围':'')}}).catch(error=>{if(!controller.signal.aborted)setSearchStatus(String(error))})},200);return()=>{clearTimeout(timer);controller.abort()}},[query,searchOpen])
  const savePreferences=async(change:Partial<SidebarPreferences>,rename_section?:{from:string;to:string})=>{if(preferenceBusy)return;setPreferenceBusy(true);setPreferenceError('');try{let pending={...preferences,...change};if(rename_section){const {from,to}=rename_section;pending={...pending,sections:projectSections.filter(value=>value!=='项目'&&value!==from).concat(to?[to]:[]),thread_sections:Object.fromEntries(Object.entries(pending.thread_sections).flatMap(([id,section])=>section!==from?[[id,section]]:to?[[id,to]]:[]))}}const next=await sidebarApi({...pending,...(rename_section?{rename_section}:{})});setPreferences(next);if(rename_section)await onProjectsChanged()}catch(error){setPreferenceError(String(error));void sidebarApi().then(setPreferences).catch(()=>{})}finally{setPreferenceBusy(false)}}
  const [expandedCounts, setExpandedCounts] = useState<Map<string,number>>(()=>new Map())
  const [collapsedProjects, setCollapsedProjects] = useState<Set<string>>(() => new Set())
  const toggleProject = (id: string) => setCollapsedProjects(current => {
    const next = new Set(current)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    return next
  })
  const clampWidth = (width: number) => Math.max(290, Math.min(Number.isFinite(width) ? width : 340, 520, window.innerWidth - 240))
  const [width, setWidth] = useState(() => clampWidth(Number(localStorage.getItem('sidebar-width') || 340)))
  useEffect(() => {
    const adapt = () => setWidth(value => clampWidth(value))
    const sync=(event:Event)=>{if(event instanceof StorageEvent&&event.key!=='sidebar-width')return;setWidth(clampWidth(Number(localStorage.getItem('sidebar-width')||340)))}
    window.addEventListener('resize', adapt)
    window.addEventListener('storage',sync)
    window.addEventListener('nexus:sidebar-width-changed',sync)
    return () => {window.removeEventListener('resize', adapt);window.removeEventListener('storage',sync);window.removeEventListener('nexus:sidebar-width-changed',sync)}
  }, [])
  const saveWidth = (next: number) => { const value = clampWidth(next); setWidth(value); localStorage.setItem('sidebar-width', String(value)); window.dispatchEvent(new Event('nexus:sidebar-width-changed')) }
  const drag = useRef<{pointerId:number;start:number;initial:number;current:number}|null>(null)
  if (collapsed) return null
  const maxWidth=Math.max(290,Math.min(520,window.innerWidth-240))
  const resizer = <div className="sidebar-resizer" role="separator" aria-label="调整侧边栏宽度" aria-orientation="vertical" aria-valuemin={290} aria-valuemax={maxWidth} aria-valuenow={width} tabIndex={0}
    onDoubleClick={() => saveWidth(340)}
    onKeyDown={event => {
      const next=event.key==='Home'?290:event.key==='End'?maxWidth:event.key==='ArrowLeft'?width-10:event.key==='ArrowRight'?width+10:null
      if(next!==null){event.preventDefault();saveWidth(next)}
    }}
    onPointerDown={event => {
      if(event.button!==0||!event.isPrimary)return
      event.preventDefault();event.currentTarget.focus();event.currentTarget.setPointerCapture(event.pointerId)
      drag.current={pointerId:event.pointerId,start:event.clientX,initial:width,current:width}
    }}
    onPointerMove={event => {
      const pending=drag.current;if(!pending||pending.pointerId!==event.pointerId)return
      const requested=pending.initial+event.clientX-pending.start
      // Original Dri collapses below JS(minimumWidth); JS(e) is e * .5.
      if(requested<145){drag.current=null;onCollapse();return}
      pending.current=clampWidth(requested);setWidth(pending.current)
    }}
    onPointerUp={event => {
      const pending=drag.current;if(!pending||pending.pointerId!==event.pointerId)return
      drag.current=null;saveWidth(pending.current)
      if(event.currentTarget.hasPointerCapture(event.pointerId))event.currentTarget.releasePointerCapture(event.pointerId)
    }}
    onPointerCancel={event => {if(drag.current?.pointerId===event.pointerId)drag.current=null}}
    onLostPointerCapture={event => {if(drag.current?.pointerId===event.pointerId)drag.current=null}}/>
  if (managementView === 'plugins' || managementView === 'skills') return <aside id="app-shell-sidebar" className="sidebar sidebar--customize" style={{width:width-52,flexBasis:width-52}}>
    <div className="sidebar-header"><span>自定义</span></div>
    <nav className="customize-navigation" aria-label="自定义">
      <button aria-current={managementView==='plugins'?'page':undefined} onClick={()=>onManagement('plugins')}><Package size={14}/>插件</button>
      <button aria-current={managementView==='skills'?'page':undefined} onClick={()=>onManagement('skills')}><BookOpen size={14}/>技能</button>
    </nav>{resizer}
  </aside>

  const workspaceId=(thread:Thread)=>preferences.thread_projects?.[thread.id]??thread.workspace_id??'default'
  const updatedAt=(thread:Thread)=>{const value=Date.parse(thread.updated_at||'');return Number.isFinite(value)?value:0}
  const newestFirst=(a:Thread,b:Thread)=>updatedAt(b)-updatedAt(a)
  const runningFirst=(a:Thread,b:Thread)=>Number(!!b.active_run)-Number(!!a.active_run)
  const visibleThreads=threads.filter(thread=>!thread.archived)
  const queryText=query.trim().toLocaleLowerCase()
  const matchesTitle=(thread:Thread)=>thread.title.toLocaleLowerCase().includes(queryText)
  const projectFor=(thread:Thread)=>projects.find(project=>project.id===workspaceId(thread))
  const hasProject=(thread:Thread)=>{const project=projectFor(thread);return !!project&&!project.projectless&&!project.closed&&project.available}
  const matchesThread=(thread:Thread)=>matchesTitle(thread)||!!projectFor(thread)?.name.toLocaleLowerCase().includes(queryText)||!!searchMatches?.has(thread.id)
  const matchesProject=(project:Project)=>!queryText||project.name.toLocaleLowerCase().includes(queryText)||threads.some(thread=>workspaceId(thread)===project.id&&matchesThread(thread))
  // No project timestamp is supplied. Derive activity from real thread updates;
  // unknown activity retains stable API order, never a fabricated date.
  const projectUpdatedAt=(project:Project)=>threads.reduce((latest,thread)=>workspaceId(thread)===project.id?Math.max(latest,updatedAt(thread)):latest,0)
  const projectSort=(items:Project[])=>preferences.sort==='manual'?manualOrder(items,preferences.project_order,project=>project.id):[...items].sort((a,b)=>projectUpdatedAt(b)-projectUpdatedAt(a))
  // Stable partition before pagination; keep the chosen order within each state.
  const threadSort=(items:Thread[])=>(preferences.sort==='manual'?manualOrder(items,preferences.thread_order,thread=>thread.id):[...items].sort(newestFirst)).sort(runningFirst)
  const openProjects=projectSort(projects.filter(project=>!project.projectless&&!project.closed&&matchesProject(project)))
  const pinnedProjects=openProjects.filter(project=>project.pinned)
  const pinnedThreads=visibleThreads.filter(thread=>thread.pinned&&matchesThread(thread)).sort((a,b)=>runningFirst(a,b)||newestFirst(a,b))
  const projectSections=['项目',...new Set([...preferences.sections,...projects.map(project=>project.section?.trim()),...Object.values(preferences.thread_sections)].filter((section):section is string=>!!section&&section!=='项目'))]
  const recentThreads=threadSort(visibleThreads.filter(thread=>!thread.pinned&&!preferences.thread_sections[thread.id]&&!hasProject(thread)&&matchesThread(thread)))
  const archivedRecent=threads.filter(thread=>thread.archived&&!hasProject(thread)).sort(newestFirst)
  const capped=<T extends {id:string},>(items:T[],limit:number,key:string,forcedId:string|null,revealAllOnExpand=false)=>{
    if(queryText)return items
    const expanded=expandedCounts.get(key)||0
    const count=revealAllOnExpand&&expanded?items.length:limit+expanded
    const first=items.slice(0,count),forced=items.slice(count).find(item=>item.id===forcedId)
    const visible=forced?[...first,forced]:first
    // Original APo appends the forced item, then reveals a sole hidden row.
    return items.length-visible.length===1?items:visible
  }
  const expand=(key:string)=>setExpandedCounts(current=>new Map(current).set(key,(current.get(key)||0)+10))
  const pinItems=[...pinnedProjects.map(project=>({id:`project:${project.id}`,project})),...pinnedThreads.map(thread=>({id:`thread:${thread.id}`,thread}))]
  const orderedPins=(preferences.sort==='manual'?manualOrder(pinItems,preferences.pinned_order,item=>item.id):pinItems).sort((a,b)=>Number('thread'in b&&!!b.thread.active_run)-Number('thread'in a&&!!a.thread.active_run))
  const move=(order:string[],id:string,direction:number,key:'pinned_order'|'project_order'|'thread_order')=>{const index=order.indexOf(id),other=index+direction;if(index<0||other<0||other>=order.length)return;const next=[...order];[next[index],next[other]]=[next[other],next[index]];void savePreferences({sort:'manual',[key]:[...next,...preferences[key].filter(value=>!next.includes(value))]})}
  const moveThread=(thread:Thread,direction:number)=>{if(thread.pinned)move(orderedPins.map(item=>item.id),`thread:${thread.id}`,direction,'pinned_order');else move(threadSort(visibleThreads.filter(item=>!item.pinned&&(preferences.thread_sections[item.id]||'')===(preferences.thread_sections[thread.id]||'')&&workspaceId(item)===workspaceId(thread))).map(item=>item.id),thread.id,direction,'thread_order')}
  const moveProject=(project:Project,direction:number)=>{if(project.pinned)move(orderedPins.map(item=>item.id),`project:${project.id}`,direction,'pinned_order');else move(openProjects.filter(item=>!item.pinned&&(item.section||'')===(project.section||'')).map(item=>item.id),project.id,direction,'project_order')}
  const renderThread=(thread:Thread)=><ThreadRow key={thread.id} thread={thread} menuOpen={threadActions.targetId===thread.id} snippet={queryText?searchMatches?.get(thread.id):undefined} onMenu={(thread,x,y,target)=>void threadActions.open(thread,x,y,target)} onMove={direction=>moveThread(thread,direction)} projectName={projectFor(thread)?.name||workspaceId(thread)} active={activeId===thread.id} busy={busy||preferenceBusy} onSelect={()=>onSelect(thread.id)} onChanged={onProjectsChanged} onArchived={()=>onThreadArchived(thread.id)}/>
  const renderProject=(project:Project)=>{
    const all=visibleThreads.filter(thread=>workspaceId(thread)===project.id)
    // Pinned chats belong to the global pins, including under pinned projects.
    const items=project.available?threadSort(all.filter(thread=>!thread.pinned&&!preferences.thread_sections[thread.id]&&matchesThread(thread))):[]
    const archived=project.available?threads.filter(thread=>workspaceId(thread)===project.id&&thread.archived).sort(newestFirst):[]
    const key='project:'+project.id,isCollapsed=!queryText&&collapsedProjects.has(project.id)
    const shown=capped(items,5,key,activeId)
    return <section className="sidebar-project-group" key={project.id}>
      <ProjectHeading project={project} count={all.length} sections={projectSections.filter(section=>section!=='项目')} onMove={direction=>moveProject(project,direction)} collapsed={isCollapsed} selected={projectId===project.id} busy={busy||preferenceBusy||threads.some(thread=>workspaceId(thread)===project.id&&thread.active_run)} onToggle={()=>toggleProject(project.id)} onNew={()=>{setCollapsedProjects(current=>{const next=new Set(current);next.delete(project.id);return next});onProject(project.id)}} onRemove={()=>onCloseProject(project.id)} onChanged={onProjectsChanged} onArchived={()=>onArchived(project.id)}/>
      <div className="project-thread-list" id={'project-threads-'+project.id} hidden={isCollapsed}>
        {shown.map(renderThread)}
        {shown.length<items.length?<button className="show-project-threads" onClick={()=>expand(key)}>展开显示</button>:null}
        {archived.length?<details className="archived-thread-list"><summary>已归档聊天 · {archived.length}</summary>{archived.filter(matchesThread).map(renderThread)}</details>:null}
      </div>
    </section>
  }
  return <aside id="app-shell-sidebar" className="sidebar" style={{width:width-52,flexBasis:width-52}}>
    <div className="sidebar-header"><div className="workspace-switcher"><span>NEXUS · 星枢</span></div><div className="sidebar-actions"><button ref={searchTrigger} className="icon-button" aria-label="搜索" onClick={()=>setSearchOpen(value=>!value)}><Search size={16}/></button><ActionMenu label="侧栏选项" className="icon-button" actions={[{id:'organize',label:'整理侧栏',onSelect:()=>setOrganizeOpen(true)}]}><Ellipsis size={16}/></ActionMenu></div></div>
    <div className="new-chat-actions"><button className="new-thread" disabled={busy} onClick={onNew}><SquarePen size={18}/><span>新聊天</span></button>{onNewProjectless?<ActionMenu label="新聊天选项" className="icon-button" disabled={busy} actions={[{id:'projectless',label:'无项目聊天',onSelect:onNewProjectless}]}><ChevronDown size={13}/></ActionMenu>:null}</div>
    {searchOpen?<div className="sidebar-search"><input ref={searchInput} aria-label="搜索会话" autoFocus onKeyDown={event=>{if(event.key==='Escape'){event.preventDefault();setSearchOpen(false);setQuery('');searchTrigger.current?.focus()}}} placeholder="搜索会话…" value={query} onChange={event=>setQuery(event.target.value)}/><button className="icon-button" aria-label="清除搜索" onClick={()=>{setQuery('');setSearchOpen(false)}}>×</button></div>:null}
    {searchStatus?<p role="status" className="thread-action-error">{searchStatus}</p>:null}
    <DialogSurface open={organizeOpen} title="整理侧栏" closeLabel="关闭侧栏设置" onClose={()=>setOrganizeOpen(false)} busy={preferenceBusy} className="sidebar-organize-dialog"><div className="sidebar-preferences"><label>排序方式<select aria-label="侧栏排序方式" disabled={busy||preferenceBusy} value={preferences.sort} onChange={event=>void savePreferences({sort:event.target.value as SidebarPreferences['sort']})}><option value="updated_at">最近更新</option><option value="manual">手动排序</option></select></label><form onSubmit={event=>{event.preventDefault();const name=newSection.trim();if(name&&!projectSections.includes(name)){void savePreferences({sections:[...projectSections.filter(value=>value!=='项目'),name]});setNewSection('')}}}><label>新建分区<input aria-label="侧栏新分区名称" maxLength={60} value={newSection} onChange={event=>setNewSection(event.target.value)}/></label><button disabled={busy||preferenceBusy||!newSection.trim()||projectSections.includes(newSection.trim())}>创建分区</button></form>
     {sectionEdit?<form onSubmit={event=>{event.preventDefault();const to=sectionEdit.to.trim();if(to&&to!==sectionEdit.from){void savePreferences({}, {from:sectionEdit.from,to});setSectionEdit(null)}}}><label>分区名称<input aria-label="侧栏分区名称" maxLength={60} value={sectionEdit.to} onChange={event=>setSectionEdit({...sectionEdit,to:event.target.value})}/></label><button disabled={busy||preferenceBusy||!sectionEdit.to.trim()||sectionEdit.to===sectionEdit.from||projectSections.includes(sectionEdit.to.trim())}>保存分区名称</button><button type="button" onClick={()=>setSectionEdit(null)}>取消改名</button></form>:null}
    </div></DialogSurface>
    {preferenceError?<p role="alert" className="thread-action-error">{preferenceError}</p>:null}
    <div className="thread-list">
      {pinnedProjects.length||pinnedThreads.length?<section aria-label="置顶">
        <h2 className="project-group-label">置顶</h2>
        {orderedPins.map(item=><Fragment key={item.id}>{'project'in item?renderProject(item.project):renderThread(item.thread)}</Fragment>)}
      </section>:null}
      {projectSections.map(section=>{
        const items=openProjects.filter(project=>!project.pinned&&(project.section?.trim()||'项目')===section)
        const sectionThreads=section==='项目'?[]:threadSort(visibleThreads.filter(thread=>!thread.pinned&&preferences.thread_sections[thread.id]===section&&matchesThread(thread)))
        const shown=section==='项目'?capped(items,5,'projects',projectId,true):items
        return <section aria-label={section} key={section}>
          {section==='项目'?<div className="sidebar-section-label"><span>项目</span><button className="icon-button" disabled={busy} title="打开项目文件夹" aria-label="打开项目文件夹" onClick={onOpenProject}><Plus size={17}/></button></div>:<div className="sidebar-section-label"><h2 className="project-group-label">{section}</h2><button disabled={busy||preferenceBusy} aria-label={`重命名分区 ${section}`} onClick={()=>{setSectionEdit({from:section,to:section});setOrganizeOpen(true)}}>改名</button><button disabled={busy||preferenceBusy} aria-label={`上移分区 ${section}`} onClick={()=>{const sections=projectSections.filter(value=>value!=='项目'),index=sections.indexOf(section);if(index>0){[sections[index],sections[index-1]]=[sections[index-1],sections[index]];void savePreferences({sections})}}}>↑</button><button disabled={busy||preferenceBusy} aria-label={`删除分区 ${section}`} onClick={()=>{if(window.confirm(`删除分区“${section}”并将项目和聊天移回默认位置？`))void savePreferences({}, {from:section,to:''})}}>删除</button></div>}
          {shown.map(renderProject)}
          {sectionThreads.map(renderThread)}
          {shown.length<items.length?<button className="show-project-threads" onClick={()=>expand('projects')}>展开显示</button>:null}
        </section>
      })}
      {recentThreads.length||archivedRecent.length?<section aria-label="最近">
        <h2 className="project-group-label">最近</h2>
        {capped(recentThreads,10,'recent',activeId).map(renderThread)}
        {capped(recentThreads,10,'recent',activeId).length<recentThreads.length?<button className="show-project-threads" onClick={()=>expand('recent')}>展开显示</button>:null}
        {archivedRecent.length?<details className="archived-thread-list"><summary>已归档聊天 · {archivedRecent.length}</summary>{archivedRecent.filter(matchesThread).map(renderThread)}</details>:null}
      </section>:null}
    </div>
    {resizer}
    {threadActions.surface}
  </aside>
}
