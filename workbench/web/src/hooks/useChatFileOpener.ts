import { useCallback, useEffect, useRef, useState, type RefObject } from 'react'
import { type Artifact } from '../components/ArtifactViewer'
import { type ShellHandle } from '../components/WorkspaceShell'
import { devApi } from '../lib/developer'
import type { FileReference } from '../lib/file-reference'

export interface ArtifactOpenRequest {
  path: string
  nonce: number
  line?: number
  column?: number
}

export interface SearchFileRequest extends ArtifactOpenRequest {
  projectId: string
}

export interface FileReviewRequest {
  project: string
  thread: string | null
  path: string
  nonce: number
}

export interface FileImagePreview {
  owner: string
  url: string
  name: string
}

export interface VerifiedFilePreview {
  owner: string
  name: string
  artifact?: Artifact
  text?: string
}

interface UseChatFileOpenerOptions {
  workspaceId: string
  activeId: string | null
  editorDirty: boolean
  loadingThread: boolean
  shellRef: RefObject<ShellHandle | null>
  onError: (message: string) => void
}

export function useChatFileOpener({
  workspaceId,
  activeId,
  editorDirty,
  loadingThread,
  shellRef,
  onError,
}: UseChatFileOpenerOptions) {
  const [artifactRequest, setArtifactRequest] = useState<ArtifactOpenRequest>()
  const [searchFileRequest, setSearchFileRequest] = useState<SearchFileRequest>()
  const [fileReviewRequest, setFileReviewRequest] = useState<FileReviewRequest | null>(null)
  const [fileImage, setFileImage] = useState<FileImagePreview>()
  const [verifiedPreview, setVerifiedPreview] = useState<VerifiedFilePreview>()

  const fileOpenSequence = useRef(0)
  const fileOpenOwner = useRef('')
  fileOpenOwner.current = JSON.stringify([workspaceId, activeId])

  const currentFileImage = fileImage?.owner === fileOpenOwner.current ? fileImage : undefined
  const currentVerifiedPreview =
    verifiedPreview?.owner === fileOpenOwner.current ? verifiedPreview : undefined

  useEffect(() => {
    return () => {
      if (fileImage) URL.revokeObjectURL(fileImage.url)
    }
  }, [fileImage])

  useEffect(() => {
    fileOpenSequence.current++
    setFileImage(undefined)
    setVerifiedPreview(undefined)
  }, [workspaceId, activeId])

  useEffect(() => {
    if (!searchFileRequest) return
    if (searchFileRequest.projectId !== workspaceId) {
      setSearchFileRequest(undefined)
      return
    }
    if (loadingThread) return
    setArtifactRequest(searchFileRequest)
    shellRef.current?.open('editor')
    setSearchFileRequest(undefined)
  }, [searchFileRequest, workspaceId, loadingThread, shellRef])

  const openChatFile = useCallback(
    async (fileRef: FileReference) => {
      if (editorDirty) {
        onError('请先保存或关闭当前文件草稿，再打开交付文件。')
        return
      }
      const owner = fileOpenOwner.current
      const sequence = ++fileOpenSequence.current
      const query = {
        path: fileRef.path,
        ...(fileRef.runId ? { run_id: fileRef.runId } : {}),
        ...(fileRef.verifiedSha256 ? { verified_sha256: fileRef.verifiedSha256 } : {}),
      }
      const scope = { projectId: workspaceId, threadId: activeId }
      const isCurrent = () =>
        fileOpenOwner.current === owner && sequence === fileOpenSequence.current
      try {
        const target = await devApi(scope, 'file-target', undefined, query)
        if (!isCurrent()) return
        if (fileRef.download || target.kind === 'binary' || target.kind === 'image') {
          const file = await devApi(scope, 'file-download', undefined, {
            ...query,
            version: target.version,
          })
          if (!isCurrent()) return
          const bytes = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0))
          const url = URL.createObjectURL(new Blob([bytes], { type: file.mime_type }))
          if (target.kind === 'image' && !fileRef.download) {
            setFileImage({ owner, url, name: file.name })
          } else {
            const anchor = document.createElement('a')
            anchor.href = url
            anchor.download = file.name
            anchor.click()
            setTimeout(() => URL.revokeObjectURL(url), 1000)
          }
        } else if (fileRef.verifiedSha256) {
          const artifact = target.kind === 'artifact'
          const data = await devApi(scope, artifact ? 'artifacts' : 'files', undefined, {
            path: target.path,
          })
          if (!isCurrent()) return
          if (data.version !== fileRef.verifiedSha256) {
            throw Error('文件已变化，请刷新验收记录后再打开。')
          }
          setVerifiedPreview({
            owner,
            name: target.name,
            ...(artifact ? { artifact: data } : { text: data.content }),
          })
        } else {
          setArtifactRequest({
            path: target.path,
            line: fileRef.line,
            column: fileRef.column,
            nonce: performance.now(),
          })
          shellRef.current?.open('editor')
        }
      } catch (caught) {
        if (isCurrent()) onError(`无法打开交付文件：${String(caught)}`)
      }
    },
    [workspaceId, activeId, editorDirty, onError, shellRef],
  )

  return {
    artifactRequest,
    setArtifactRequest,
    searchFileRequest,
    setSearchFileRequest,
    fileReviewRequest,
    setFileReviewRequest,
    setFileImage,
    setVerifiedPreview,
    currentFileImage,
    currentVerifiedPreview,
    fileOpenOwner,
    openChatFile,
  }
}
