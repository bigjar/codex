import { BookOpen, CalendarClock, FolderKanban, Package } from 'lucide-react'

type Props = {
  active: 'projects' | 'plugins' | 'skills' | 'scheduled'
  onProjects: () => void
  onManagement: (view: 'plugins' | 'skills' | 'scheduled') => void
}

export function NavigationRail({active, onProjects, onManagement}: Props) {
  return <aside className="navigation-rail" aria-label="应用导航">
    <div className="navigation-rail-brand" aria-label="NEXUS · 星枢">N</div>
    <nav aria-label="项目导航">
      <button aria-label="项目" title="项目" aria-current={active === 'projects' ? 'page' : undefined} onClick={onProjects}><FolderKanban size={20}/></button>
    </nav>
    <div className="navigation-rail-divider"/>
    <nav aria-label="扩展管理">
      <button aria-label="插件" title="插件" aria-current={active === 'plugins' ? 'page' : undefined} onClick={() => onManagement('plugins')}><Package size={20}/></button>
      <button aria-label="技能" title="技能" aria-current={active === 'skills' ? 'page' : undefined} onClick={() => onManagement('skills')}><BookOpen size={20}/></button>
    </nav>
    <nav aria-label="任务管理">
      <button aria-label="定时任务" title="定时任务" aria-current={active === 'scheduled' ? 'page' : undefined} onClick={() => onManagement('scheduled')}><CalendarClock size={20}/></button>
    </nav>
  </aside>
}
