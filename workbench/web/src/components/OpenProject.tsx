import { useEffect, useRef, useState } from 'react'
import { ChevronDown, Folder, FolderPlus, X } from 'lucide-react'
import { projectApi, type Project } from './ProjectFiles'
import './project-dialog.css'

export function OpenProject({onOpen, onClose}: {onOpen: (project: Project) => void; onClose: () => void}) {
  const [name, setName] = useState('')
  const [folders, setFolders] = useState<string[]>([])
  const [manual, setManual] = useState(false)
  const [path, setPath] = useState('')
  const [reviewed, setReviewed] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const dialog = useRef<HTMLFormElement>(null)
  const previousFocus = useRef(document.activeElement as HTMLElement | null)
  const nameEdited = useRef(false)
  const pending = useRef(false)

  useEffect(() => {
    dialog.current?.querySelector<HTMLInputElement>('input')?.focus()
    return () => previousFocus.current?.focus()
  }, [])

  function addFolder(value: string) {
    const selected = value.trim().replace(/\/+$/, '') || (value.trim() === '/' ? '/' : '')
    if (!selected) return
    if (!selected.startsWith('/')) {setError('请输入文件夹的绝对路径'); return}
    setFolders(current => current.includes(selected) ? current : [...current, selected])
    if (!nameEdited.current && !folders.length) setName(selected.split('/').filter(Boolean).pop() || '项目')
    setReviewed(false); setPath(''); setManual(false); setError('')
  }

  async function pickFolder() {
    if (pending.current) return
    pending.current = true; setBusy(true); setError('')
    try {
      const selected = window.workbenchDesktop
        ? await window.workbenchDesktop.pickDirectory()
        : (await projectApi('/pick', {method: 'POST'})).path
      if (selected) addFolder(selected)
    } catch (error) {setError(String(error))}
    finally {pending.current = false; setBusy(false)}
  }

  async function create() {
    if (pending.current || !name.trim() || !folders.length || (folders.length > 1 && !reviewed)) return
    pending.current = true; setBusy(true); setError('')
    try {
      let project: Project = await projectApi('', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({path: folders[0], ...(folders.length > 1 ? {folders: folders.map(path => ({path})), reviewed} : {})})})
      if (nameEdited.current && project.name !== name.trim()) project = await projectApi('/' + encodeURIComponent(project.id), {method: 'PATCH', headers: {'Content-Type': 'application/json'}, body: JSON.stringify({name: name.trim()})})
      onOpen(project)
    } catch (error) {setError(String(error))}
    finally {pending.current = false; setBusy(false)}
  }

  return <div className="project-overlay project-create-overlay" onClick={event => {if (event.target === event.currentTarget && !pending.current) onClose()}}>
    <form ref={dialog} role="dialog" aria-modal="true" aria-labelledby="create-project-title" aria-busy={busy} className="project-dialog project-create-dialog" onSubmit={event => {event.preventDefault(); void create()}} onKeyDown={event => {
      if (event.key === 'Escape') {event.preventDefault(); event.stopPropagation(); if (!pending.current) {if (manual) setManual(false); else onClose()}}
      if (event.key === 'Tab') {
        const items = Array.from(dialog.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled)') || []).filter(item => item.getClientRects().length)
        const first = items[0], last = items[items.length - 1]
        if (event.shiftKey && document.activeElement === first) {event.preventDefault(); last?.focus()}
        else if (!event.shiftKey && document.activeElement === last) {event.preventDefault(); first?.focus()}
      }
    }}>
      <header className="project-create-header"><h2 id="create-project-title">创建项目</h2><button type="button" className="project-create-close" aria-label="关闭创建项目" disabled={busy} onClick={onClose}><X size={16}/></button></header>
      <div className="project-name-field"><span className="project-name-icon"><Folder size={16}/></span><input autoFocus aria-label="项目名称" placeholder="项目名称" value={name} maxLength={100} disabled={busy} onChange={event => {nameEdited.current = true; setName(event.target.value)}}/></div>
      <section className="project-create-sources" aria-label="源文件夹">
        <h3>源文件夹</h3>
        <div className={'project-source-box' + (folders.length ? ' project-source-box--filled' : '')}>
          {folders.map((folder, index) => <div className="project-source-row" key={folder}>
            <Folder size={18}/><span className="project-source-path" title={folder}><strong>{folder.split('/').filter(Boolean).pop() || '/'}</strong><small>{folder}</small></span>
            {folders.length > 1 && (index === 0 ? <span className="project-primary-label">主目录</span> : <button type="button" className="project-source-primary" disabled={busy} onClick={() => {setFolders(current => [folder, ...current.filter(value => value !== folder)]); setReviewed(false)}}>设为主目录</button>)}
            <button type="button" className="project-source-remove" aria-label={`移除文件夹 ${folder}`} disabled={busy} onClick={() => {setFolders(current => current.filter(value => value !== folder)); setReviewed(false)}}><X size={16}/></button>
          </div>)}
          <div className="project-source-add">
            <button type="button" className="project-source-location" aria-expanded={manual} aria-controls="project-manual-path" disabled={busy} onClick={() => setManual(value => !value)}>在此电脑上添加文件夹 <ChevronDown size={16}/></button>
            <button type="button" className="project-source-picker" disabled={busy} onClick={() => void pickFolder()}><FolderPlus size={16}/>添加</button>
          </div>
        </div>
        {manual && <div className="project-manual-path" id="project-manual-path"><label htmlFor="project-folder-path">文件夹绝对路径</label><div><input id="project-folder-path" autoFocus placeholder="/Users/你的名字/code/project" value={path} disabled={busy} onChange={event => setPath(event.target.value)} onKeyDown={event => {if (event.key === 'Enter') {event.preventDefault(); addFolder(path)}}}/><button type="button" disabled={busy || !path.trim()} onClick={() => addFolder(path)}>添加文件夹</button></div></div>}
        {folders.length > 1 && <label className="project-source-review"><input type="checkbox" checked={reviewed} disabled={busy} onChange={event => setReviewed(event.target.checked)}/>已核对以上目录并允许项目读取和修改</label>}
      </section>
      {error && <p className="project-create-error" role="alert">{error}</p>}
      <footer className="project-create-actions"><button type="button" className="project-create-cancel" disabled={busy} onClick={onClose}>取消</button><button type="submit" className="project-create-submit" disabled={busy || !name.trim() || !folders.length || (folders.length > 1 && !reviewed)}>{busy ? '正在创建…' : '创建项目'}</button></footer>
    </form>
  </div>
}
