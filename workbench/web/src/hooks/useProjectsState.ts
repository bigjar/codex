import { useCallback, useEffect, useRef, useState, type MutableRefObject } from 'react'
import { projectApi, type Project } from '../components/ProjectFiles'
import { projectPermissionResetPrefix } from '../components/ThreadActions'
import {
  projectPermission,
  projectPermissionChangedKey,
  type PermissionPreset,
} from '../lib/project-permissions'
import type { PermissionMode } from '../types'

interface UseProjectsStateOptions {
  workspaceId: string
  activeIdRef: MutableRefObject<string | null>
  onError: (message: string) => void
  onThreadPermissionReset: (threadId: string) => void
}

export function useProjectsState({
  workspaceId,
  activeIdRef,
  onError,
  onThreadPermissionReset,
}: UseProjectsStateOptions) {
  const [projects, setProjects] = useState<Project[]>([])
  const [projectsLoaded, setProjectsLoaded] = useState(false)
  const [permissionSelection, setPermissionSelection] = useState<
    (PermissionPreset & { projectId: string }) | null
  >(null)
  const [permissionSaving, setPermissionSaving] = useState(false)

  const permissionSaveRef = useRef(false)
  const projectPermissionWrites = useRef(new Map<string, PermissionPreset>())
  const projectRefreshSequence = useRef(0)

  const selectedPermission =
    permissionSelection?.projectId === workspaceId
      ? permissionSelection
      : projectPermission(projects.find((project) => project.id === workspaceId))

  const { permission_mode: permissionMode, full_access_approved: fullAccessApproved } =
    selectedPermission

  const permissionContextRef = useRef({ projectId: workspaceId, approved: fullAccessApproved })
  permissionContextRef.current = { projectId: workspaceId, approved: fullAccessApproved }

  const refreshProjects = useCallback(async () => {
    // An older list response must not overwrite a newer confirmed permission save.
    const sequence = ++projectRefreshSequence.current
    const writes = new Map(projectPermissionWrites.current)
    const value = await projectApi('')
    if (sequence !== projectRefreshSequence.current) return
    setProjects(
      value.projects.map((project: Project) => {
        const saved = projectPermissionWrites.current.get(project.id)
        return saved && saved !== writes.get(project.id)
          ? { ...project, permission_preset: saved }
          : project
      }),
    )
    setProjectsLoaded(true)
  }, [])

  useEffect(() => {
    void refreshProjects().catch((caught) => onError(String(caught)))
  }, [onError, refreshProjects])

  const onResetRef = useRef(onThreadPermissionReset)
  onResetRef.current = onThreadPermissionReset

  useEffect(() => {
    const handleStorage = (event: StorageEvent) => {
      if (event.key === projectPermissionChangedKey && event.newValue) {
        try {
          const changed = JSON.parse(event.newValue)
          if (changed.projectId === permissionContextRef.current.projectId) {
            setProjectsLoaded(false)
          }
        } catch {
          return
        }
        void refreshProjects().catch((error) => onError(`项目权限读取失败：${error}`))
        return
      }
      const id = activeIdRef.current
      if (id && event.key === projectPermissionResetPrefix + id && event.newValue) {
        onResetRef.current(id)
      }
    }
    window.addEventListener('storage', handleStorage)
    return () => window.removeEventListener('storage', handleStorage)
  }, [activeIdRef, onError, refreshProjects])

  const changePermission = useCallback(
    (mode: PermissionMode, approved: boolean) => {
      if (permissionSaveRef.current || !projectsLoaded) return
      const projectId = workspaceId
      const threadId = activeIdRef.current
      permissionSaveRef.current = true
      setPermissionSaving(true)
      onError('')
      void projectApi('/' + encodeURIComponent(projectId) + '/permissions', {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          permission_mode: mode,
          full_access_approved: mode === 'full-access' && approved,
        }),
      })
        .then((preset: PermissionPreset) => {
          projectPermissionWrites.current.set(projectId, preset)
          try {
            localStorage.setItem(
              projectPermissionChangedKey,
              JSON.stringify({ projectId, nonce: crypto.randomUUID() }),
            )
          } catch {
            /* The server remains the persistent authority. */
          }
          setProjects((current) =>
            current.map((project) =>
              project.id === projectId ? { ...project, permission_preset: preset } : project,
            ),
          )
          if (
            permissionContextRef.current.projectId === projectId &&
            activeIdRef.current === threadId
          ) {
            setPermissionSelection(null)
          }
        })
        .catch((error) => onError(`项目权限保存失败：${error}`))
        .finally(() => {
          permissionSaveRef.current = false
          setPermissionSaving(false)
        })
    },
    [activeIdRef, onError, projectsLoaded, workspaceId],
  )

  return {
    projects,
    setProjects,
    projectsLoaded,
    permissionSelection,
    setPermissionSelection,
    permissionSaving,
    permissionSaveRef,
    permissionContextRef,
    permissionMode,
    fullAccessApproved,
    refreshProjects,
    changePermission,
  }
}
