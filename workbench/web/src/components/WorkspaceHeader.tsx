import {
  Ellipsis,
  Folder,
  Globe,
  History,
  Monitor,
  PanelRight,
  Settings2,
  TerminalSquare,
  Workflow,
} from 'lucide-react'
import type { MutableRefObject } from 'react'
import type { ManagementView } from '../hooks/useWindowNavigation'
import type { ConversationMessage, RunEvent } from '../types'
import { ChatContext } from './ChatContext'
import { ActionMenu } from './InteractionSurface'
import type { ShellHandle } from './WorkspaceShell'
import { utilityLabels, type WorkspaceUtility } from './WorkspaceUtilities'

interface WorkspaceHeaderProps {
  hidden: boolean
  managementView: ManagementView | null
  onExitManagement: () => void
  workspaceId: string
  projectName: string
  activeId: string | null
  activeTitle?: string
  messages: ConversationMessage[]
  events: RunEvent[]
  loadingThread: boolean
  browserInputBusy: boolean
  workflowBusy: boolean
  running: boolean
  editorDirty: boolean
  developerPending: boolean
  browserPanelOpen: boolean
  terminalOpen: boolean
  contentPanelOpen: boolean
  contentLabel: string
  view: 'chat' | 'trace'
  shellRef: MutableRefObject<ShellHandle | null>
  browserAutoOpenRef: MutableRefObject<boolean>
  contentToggleRef: MutableRefObject<HTMLButtonElement | null>
  contentAnchor: () => HTMLButtonElement | null
  onOpenUtility: (tab: WorkspaceUtility) => void
  onOpenManagement: (view: ManagementView) => void
  onToggleComputerPanel: () => void
  onCloseComputerPanel: () => void
  onSetView: (next: 'chat' | 'trace') => void
}

export function WorkspaceHeader({
  hidden,
  managementView,
  onExitManagement,
  workspaceId,
  projectName,
  activeId,
  activeTitle,
  messages,
  events,
  loadingThread,
  browserInputBusy,
  workflowBusy,
  running,
  editorDirty,
  developerPending,
  browserPanelOpen,
  terminalOpen,
  contentPanelOpen,
  contentLabel,
  view,
  shellRef,
  browserAutoOpenRef,
  contentToggleRef,
  contentAnchor,
  onOpenUtility,
  onOpenManagement,
  onToggleComputerPanel,
  onCloseComputerPanel,
  onSetView,
}: WorkspaceHeaderProps) {
  return (
    <header className="workspace-header" style={{ display: hidden ? 'none' : undefined }}>
      <div className="workspace-header-identity">
        {managementView ? (
          <strong>
            {managementView === 'scheduled'
              ? '定时任务'
              : managementView === 'skills'
                ? '技能'
                : '插件'}
          </strong>
        ) : (
          <>
            <button
              type="button"
              className="workspace-project-context"
              aria-label="当前项目"
              onClick={() => onOpenUtility('project')}
              title={projectName}
            >
              <Folder size={15} />
            </button>
            <strong className="workspace-thread-title" title={activeTitle || '新任务'}>
              {activeTitle || '新任务'}
            </strong>
          </>
        )}
      </div>
      <div className="workspace-header-tools">
        {managementView ? (
          <button className="integration-button" onClick={onExitManagement}>
            返回对话
          </button>
        ) : (
          <>
            <ActionMenu
              label="更多聊天操作"
              className="icon-button"
              actions={[
                {
                  id: 'content',
                  label: '打开内容标签',
                  onSelect: () => {
                    const anchor = contentAnchor()
                    if (anchor) shellRef.current?.openChooser(anchor)
                  },
                },
                {
                  id: 'task',
                  label: utilityLabels.task,
                  icon: <Settings2 size={15} />,
                  onSelect: () => onOpenUtility('task'),
                },
                {
                  id: 'history',
                  label: utilityLabels.history,
                  icon: <History size={15} />,
                  onSelect: () => onOpenUtility('history'),
                },
                {
                  id: 'workflow',
                  label: utilityLabels.workflow,
                  icon: <Workflow size={15} />,
                  onSelect: () => onOpenUtility('workflow'),
                },
                {
                  id: 'remote',
                  label: utilityLabels.remote,
                  onSelect: () => onOpenUtility('remote'),
                },
                {
                  id: 'project',
                  label: utilityLabels.project,
                  separator: true,
                  icon: <Folder size={15} />,
                  onSelect: () => onOpenUtility('project'),
                },
                {
                  id: 'environment',
                  label: utilityLabels.environment,
                  onSelect: () => onOpenUtility('environment'),
                },
                {
                  id: 'browser',
                  label: '浏览器',
                  icon: <Globe size={15} />,
                  separator: true,
                  onSelect: () => {
                    if (browserPanelOpen) {
                      browserAutoOpenRef.current = false
                      shellRef.current?.hideBrowser()
                    } else {
                      onCloseComputerPanel()
                      shellRef.current?.open('browser')
                    }
                  },
                },
                {
                  id: 'computer',
                  label: '桌面',
                  icon: <Monitor size={15} />,
                  onSelect: () => {
                    onToggleComputerPanel()
                    shellRef.current?.hideBrowser()
                  },
                },
                {
                  id: 'terminal',
                  label: '切换终端面板',
                  disabled: developerPending,
                  detail: terminalOpen ? '隐藏当前终端' : '打开或恢复终端',
                  icon: <TerminalSquare size={15} />,
                  onSelect: () => shellRef.current?.toggleTerminal(),
                },
                {
                  id: 'content-toggle',
                  label: contentLabel,
                  onSelect: () => shellRef.current?.toggleContent(),
                },
                {
                  id: 'trace',
                  label: view === 'trace' ? '返回对话' : '查看运行轨迹',
                  onSelect: () => onSetView(view === 'trace' ? 'chat' : 'trace'),
                },
              ]}
            >
              <Ellipsis size={18} />
            </ActionMenu>
            <ChatContext
              key={JSON.stringify([workspaceId, activeId])}
              projectId={workspaceId}
              threadId={activeId}
              projectName={projectName}
              messages={messages}
              events={events}
              disabled={loadingThread || browserInputBusy || workflowBusy}
              running={running}
              sourceDisabled={!running && editorDirty}
              onReview={() => shellRef.current?.open('review')}
              onTrace={() => onSetView('trace')}
              onHistory={() => onOpenUtility('history')}
              onSources={() => onOpenManagement('plugins')}
              onAddSource={() => {
                const button = document.querySelector<HTMLButtonElement>(
                  '.composer button[aria-label="添加内容"]',
                )
                if (!button || button.disabled || !button.getClientRects().length) return false
                button.focus()
                button.click()
                return true
              }}
            />
            <button
              ref={contentToggleRef}
              type="button"
              className="icon-button workspace-content-toggle"
              hidden={contentPanelOpen}
              aria-label={contentLabel}
              title={contentLabel}
              aria-expanded={contentPanelOpen}
              disabled={loadingThread || browserInputBusy}
              onClick={() => shellRef.current?.toggleContent()}
            >
              <PanelRight size={15} />
            </button>
          </>
        )}
      </div>
    </header>
  )
}
