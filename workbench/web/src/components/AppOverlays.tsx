import type { MutableRefObject, ReactNode } from 'react'
import type { AttachmentRef } from '../lib/attachments'
import type {
  ApprovalRequest,
  ConversationMessage,
  ElicitationRequest,
  ModelInfo,
  RunOptions,
  Thread,
  UserQuestionRequest,
} from '../types'
import { LocalCompanion } from './AppearanceSettings'
import { ArtifactContent, type Artifact } from './ArtifactViewer'
import { CommandSearch } from './CommandSearch'
import { DialogSurface } from './InteractionSurface'
import { MessageRetry } from './MessageRetry'
import { ModelSettings } from './ModelSettings'
import { OpenProject, type Project } from './ProjectFiles'
import type { ShellHandle } from './WorkspaceShell'
import { WorkspaceUtilities, type WorkspaceUtility } from './WorkspaceUtilities'

interface AppOverlaysProps {
  workspaceId: string
  activeId: string | null
  activeIdRef: MutableRefObject<string | null>
  shellRef: MutableRefObject<ShellHandle | null>
  projects: Project[]
  threads: Thread[]
  runOptions: RunOptions
  running: boolean
  loadingThread: boolean
  browserInputBusy: boolean
  workflowBusy: boolean
  editorDirty: boolean
  approval: ApprovalRequest | null
  question: UserQuestionRequest | null
  elicitations: ElicitationRequest[]
  currentFileImage?: { owner: string; url: string; name: string }
  onCloseFileImage: () => void
  currentVerifiedPreview?: { owner: string; name: string; text?: string; artifact?: Artifact }
  onCloseVerifiedPreview: () => void
  utility: WorkspaceUtility | null
  onSelectUtility: (tab: WorkspaceUtility) => void
  onCloseUtility: () => void
  renderUtility: (tab: WorkspaceUtility) => ReactNode
  searchOpen: boolean
  onCloseSearch: () => void
  projectDialog: boolean
  onOpenProjectDialog: () => void
  onCloseProjectDialog: () => void
  onProjectOpened: (project: Project) => void
  modelSettingsOpen: boolean
  onCloseModelSettings: () => void
  onModelSaved: (model: ModelInfo) => void
  messageRetry: { message: ConversationMessage; regenerate: boolean } | null
  onCloseMessageRetry: () => void
  onPreparedRetry: (
    threadId: string,
    text: string,
    attachments: AttachmentRef[],
  ) => Promise<void>
  onSelectThread: (id: string) => Promise<void>
  onNewThread: (projectId?: string) => void
  onNewProjectless: () => void
  onVoice: () => void
  onLeaveSettings: () => void
  onClearManagement: () => void
  onOpenSettingsGeneral: () => void
  onOpenSearchFile: (projectId: string, path: string, line?: number, column?: number) => void
  onShowChat: () => void
}

export function AppOverlays({
  workspaceId,
  activeId,
  shellRef,
  projects,
  threads,
  runOptions,
  running,
  loadingThread,
  browserInputBusy,
  workflowBusy,
  editorDirty,
  approval,
  question,
  elicitations,
  currentFileImage,
  onCloseFileImage,
  currentVerifiedPreview,
  onCloseVerifiedPreview,
  utility,
  onSelectUtility,
  onCloseUtility,
  renderUtility,
  searchOpen,
  onCloseSearch,
  projectDialog,
  onOpenProjectDialog,
  onCloseProjectDialog,
  onProjectOpened,
  modelSettingsOpen,
  onCloseModelSettings,
  onModelSaved,
  messageRetry,
  onCloseMessageRetry,
  onPreparedRetry,
  onSelectThread,
  onNewThread,
  onNewProjectless,
  onVoice,
  onLeaveSettings,
  onClearManagement,
  onOpenSettingsGeneral,
  onOpenSearchFile,
  onShowChat,
}: AppOverlaysProps) {
  return (
    <>
      <DialogSurface
        open={Boolean(currentFileImage)}
        title={currentFileImage?.name || '图片预览'}
        onClose={onCloseFileImage}
        className="delivery-image-preview"
      >
        {currentFileImage ? <img src={currentFileImage.url} alt={currentFileImage.name} /> : null}
      </DialogSurface>
      <DialogSurface
        open={Boolean(currentVerifiedPreview)}
        title={`已验证版本 · ${currentVerifiedPreview?.name ?? ''}`}
        onClose={onCloseVerifiedPreview}
        className="delivery-verified-preview"
      >
        {currentVerifiedPreview?.artifact ? (
          <ArtifactContent artifact={currentVerifiedPreview.artifact} />
        ) : (
          <pre>{currentVerifiedPreview?.text}</pre>
        )}
      </DialogSurface>
      <WorkspaceUtilities
        key={workspaceId}
        active={utility}
        onSelect={onSelectUtility}
        onClose={onCloseUtility}
        busy={workflowBusy}
        render={renderUtility}
      />
      <CommandSearch
        open={searchOpen}
        onClose={onCloseSearch}
        projects={projects}
        threads={threads}
        projectId={workspaceId}
        threadId={activeId}
        busy={browserInputBusy || loadingThread || workflowBusy || editorDirty}
        onChat={(id) => {
          onLeaveSettings()
          onClearManagement()
          void onSelectThread(id)
        }}
        onNew={() => {
          onLeaveSettings()
          onNewThread()
        }}
        onFolder={onOpenProjectDialog}
        onSettings={onOpenSettingsGeneral}
        onTerminal={() => shellRef.current?.open('terminal')}
        onFile={onOpenSearchFile}
      />
      {projectDialog ? (
        <OpenProject onClose={onCloseProjectDialog} onOpen={onProjectOpened} />
      ) : null}
      {modelSettingsOpen ? (
        <ModelSettings running={running} onClose={onCloseModelSettings} onSaved={onModelSaved} />
      ) : null}
      {messageRetry && activeId ? (
        <MessageRetry
          key={`${activeId}:${messageRetry.message.run_id}`}
          threadId={activeId}
          projectId={workspaceId}
          isolation={runOptions.isolation === 'worktree' ? 'worktree' : 'shared'}
          message={messageRetry.message}
          regenerate={messageRetry.regenerate}
          onClose={onCloseMessageRetry}
          onPrepared={onPreparedRetry}
        />
      ) : null}
      <LocalCompanion
        running={running}
        waiting={Boolean(approval || question || elicitations.length > 0)}
        onShow={onShowChat}
        onNew={onNewProjectless}
        onVoice={onVoice}
      />
    </>
  )
}
