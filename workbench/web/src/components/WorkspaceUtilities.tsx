import {useEffect, useState, type ReactNode} from 'react'
import {DialogSurface} from './InteractionSurface'

export type WorkspaceUtility = 'task' | 'project' | 'environment' | 'history' | 'workflow' | 'remote' | 'media'
export const utilityLabels: Record<WorkspaceUtility, string> = {task: '任务设置', project: '项目目录', environment: '本地环境', history: '运行记录', workflow: '会话操作', remote: '远程交接', media: '语音与图片'}

export function WorkspaceUtilities({active, onSelect, onClose, busy, render}: {active: WorkspaceUtility | null; onSelect: (tab: WorkspaceUtility) => void; onClose: () => void; busy: boolean; render: (tab: WorkspaceUtility) => ReactNode}) {
  const [visited, setVisited] = useState<WorkspaceUtility[]>([])
  useEffect(() => {if (active) setVisited(previous => previous.includes(active) ? previous : [...previous, active])}, [active])
  return <DialogSurface closeLabel="关闭聊天工具" open={active !== null} title="聊天工具" busy={busy} onClose={onClose} className="workspace-utilities">
    <div className="workspace-utilities-layout"><nav aria-label="聊天工具">{(Object.keys(utilityLabels) as WorkspaceUtility[]).map(tab => <button type="button" key={tab} aria-current={active === tab ? 'page' : undefined} disabled={busy} onClick={() => onSelect(tab)}>{utilityLabels[tab]}</button>)}</nav><div className="workspace-utilities-content">{visited.map(tab => <div className="workspace-utility-page" key={tab} hidden={active !== tab}><h3>{utilityLabels[tab]}</h3>{render(tab)}</div>)}</div></div>
  </DialogSurface>
}
