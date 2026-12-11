import { Sparkles } from 'lucide-react'
import type { Dispatch, MutableRefObject, SetStateAction } from 'react'
import type { AttachmentRef } from '../lib/attachments'
import type { ConversationMessage, ExecutionMode, ModelInfo, RunOptions } from '../types'
import { ChatWindowControls } from './KeyboardShortcutsSettings'
import { LocalEnvironmentEditor } from './LocalEnvironment'
import { MediaPanel } from './MediaPanel'
import { ProjectDirectories, type Project } from './ProjectFiles'
import { RemoteHandoff } from './RemoteHandoff'
import { RunHistory } from './RunHistory'
import { RuntimeOptions } from './RuntimeOptions'
import { SessionWorkflows } from './SessionWorkflows'
import { ThreadPermissions } from './ThreadPermissions'
import { type WorkspaceUtility } from './WorkspaceUtilities'

export interface WorkspaceUtilityContentProps {
  tab: WorkspaceUtility
  utility: WorkspaceUtility | null
  activeId: string | null
  activeIdRef: MutableRefObject<string | null>
  projects: Project[]
  currentProject?: Project
  modelInfo: ModelInfo
  runOptions: RunOptions
  setRunOptions: Dispatch<SetStateAction<RunOptions>>
  executionMode: ExecutionMode
  setExecutionMode: Dispatch<SetStateAction<ExecutionMode>>
  messages: ConversationMessage[]
  running: boolean
  loadingThread: boolean
  editorDirty: boolean
  browserInputBusy: boolean
  workflowBusy: boolean
  workflowEpoch: number
  setWorkflowBusy: Dispatch<SetStateAction<boolean>>
  setWorkflowEpoch: Dispatch<SetStateAction<number>>
  setUtility: Dispatch<SetStateAction<WorkspaceUtility | null>>
  refreshProjects: () => Promise<void>
  refreshThreads: (signal?: AbortSignal) => Promise<void>
  newThread: (projectId?: string) => void
  selectThread: (id: string) => Promise<void>
  resetRun: () => void
  connectRun: (id: string, resume: boolean) => Promise<void>
  inspectRun: (id: string) => Promise<void>
  onCompact: () => Promise<boolean>
  onReference: (ref: { text?: string; attachments?: AttachmentRef[]; nonce: number }) => void
}

export function WorkspaceUtilityContent({
  tab,
  utility,
  activeId,
  activeIdRef,
  projects,
  currentProject,
  modelInfo,
  runOptions,
  setRunOptions,
  executionMode,
  setExecutionMode,
  messages,
  running,
  loadingThread,
  editorDirty,
  browserInputBusy,
  workflowBusy,
  workflowEpoch,
  setWorkflowBusy,
  setWorkflowEpoch,
  setUtility,
  refreshProjects,
  refreshThreads,
  newThread,
  selectThread,
  resetRun,
  connectRun,
  inspectRun,
  onCompact,
  onReference,
}: WorkspaceUtilityContentProps) {
  if (tab === 'task') {
    return (
      <>
        <ThreadPermissions key={activeId || 'new'} threadId={activeId} />
        <RuntimeOptions
          embedded
          key={`settings:${projects.map((p) => p.id).join()}:${JSON.stringify([
            modelInfo.model,
            modelInfo.variants,
            modelInfo.agent_model_selection,
          ])}`}
          projectless={currentProject?.projectless}
          value={runOptions}
          onChange={setRunOptions}
          running={running}
          bound={messages.length > 0}
        />
        <div className="composer-task-mode">
          <strong>工具执行方式</strong>
          <p>直接调用工具，或使用受限程序编排多步工具；两者沿用当前权限和审批。</p>
          <button
            type="button"
            className="mode-button"
            disabled={running}
            onClick={() => setExecutionMode(executionMode === 'ptc' ? 'native' : 'ptc')}
          >
            <Sparkles size={15} />
            {executionMode === 'ptc' ? 'PTC 程序调用' : '原生工具调用'}
          </button>
        </div>
      </>
    )
  }
  if (tab === 'project') {
    return currentProject ? (
      <ProjectDirectories
        embedded
        key={currentProject.id}
        project={currentProject}
        onChanged={async (changed) => {
          await refreshProjects()
          if (changed) {
            newThread(currentProject.id)
            setWorkflowEpoch((v) => v + 1)
          }
        }}
        disabled={running || loadingThread || editorDirty}
      />
    ) : (
      <p>请先打开项目文件夹。</p>
    )
  }
  if (tab === 'environment') {
    return (
      <LocalEnvironmentEditor
        embedded
        key={runOptions.workspace_id + activeId}
        scope={{ projectId: runOptions.workspace_id, threadId: activeId }}
        disabled={running || loadingThread || editorDirty}
      />
    )
  }
  if (tab === 'history') {
    return (
      <RunHistory
        embedded
        visible={utility === 'history'}
        threadId={activeId}
        running={running}
        onFollow={(id, resume) => {
          setUtility(null)
          void connectRun(id, resume)
        }}
        onInspect={(id) => {
          setUtility(null)
          void inspectRun(id)
        }}
      />
    )
  }
  if (tab === 'workflow') {
    return (
      <>
        <ChatWindowControls threadId={activeId} />
        {activeId ? (
          <SessionWorkflows
            embedded
            key={activeId + workflowEpoch}
            threadId={activeId}
            isolation={runOptions.isolation === 'worktree' ? 'worktree' : 'shared'}
            onCompact={async () => {
              setUtility(null)
              await onCompact()
            }}
            disabled={running || loadingThread || editorDirty || browserInputBusy}
            onBusy={setWorkflowBusy}
            onChanged={async (id) => {
              await refreshThreads()
              if (activeIdRef.current === activeId) {
                resetRun()
                await selectThread(id)
                setUtility(null)
                setWorkflowEpoch((value) => value + 1)
              }
            }}
          />
        ) : (
          <p>创建聊天后可使用会话操作。</p>
        )}
      </>
    )
  }
  if (tab === 'remote') {
    return activeId ? (
      <RemoteHandoff
        embedded
        key={activeId}
        threadId={activeId}
        disabled={running || loadingThread || editorDirty || browserInputBusy}
        onBusy={setWorkflowBusy}
      />
    ) : (
      <p>创建聊天后可预览远程交接。</p>
    )
  }
  return (
    <MediaPanel
      embedded
      visible={utility === 'media'}
      key={runOptions.workspace_id + activeId}
      projectId={runOptions.workspace_id}
      threadId={activeId}
      disabled={browserInputBusy || running || loadingThread || workflowBusy}
      onTranscript={(text) => onReference({ text, nonce: Date.now() })}
      onReference={(text, attachments) => onReference({ text, attachments, nonce: Date.now() })}
      assistantText={
        [...messages].reverse().find((message) => message.role === 'assistant')?.content
      }
    />
  )
}
