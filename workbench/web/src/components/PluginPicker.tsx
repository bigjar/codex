import { Check, FilePlus2, FolderOpen, ImagePlus, Package, Plus, Search, Trash2 } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Plugin } from '../lib/integrations'
import type { PluginReference } from './PluginMention'

type Props = {
  plugins: Plugin[]
  selected: PluginReference[]
  loading: boolean
  error: string
  disabled: boolean
  contentDisabled?:boolean
  onSelect: (plugin: Plugin) => void
  onRefresh: () => void
  onManage: () => void
  onAttachLocal?: () => void
  onAttachProject?: () => void
  onMedia?: () => void
  onCleanup?: () => void
}

export function PluginPicker({plugins, selected, loading, error, disabled,contentDisabled, onSelect, onRefresh, onManage,onAttachLocal,onAttachProject,onMedia,onCleanup}: Props) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const root = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const search = useRef<HTMLInputElement>(null),popover=useRef<HTMLDivElement>(null)
  const [position,setPosition]=useState({left:12,top:12})
  useLayoutEffect(()=>{if(!open)return;const place=()=>{const anchor=trigger.current?.getBoundingClientRect(),box=popover.current?.getBoundingClientRect();if(!anchor||!box)return;const below=anchor.bottom+8;setPosition({left:Math.max(12,Math.min(anchor.left,innerWidth-box.width-12)),top:below+box.height<=innerHeight-12?below:Math.max(12,anchor.top-box.height-8)})};place();const observer=new ResizeObserver(place);if(popover.current)observer.observe(popover.current);window.addEventListener('resize',place);window.addEventListener('scroll',place,true);return()=>{observer.disconnect();window.removeEventListener('resize',place);window.removeEventListener('scroll',place,true)}},[open])
  const close = () => {setOpen(false); trigger.current?.focus()}
  useEffect(() => {
    if (!open) return
    search.current?.focus()
    const outside = (event: PointerEvent) => {if (!root.current?.contains(event.target as Node)) setOpen(false)}
    document.addEventListener('pointerdown', outside)
    window.dispatchEvent(new CustomEvent('nexus:surface-opened',{detail:'composer-add-content'}))
    const other=(event:Event)=>{if((event as CustomEvent).detail!=='composer-add-content')setOpen(false)}
    window.addEventListener('nexus:surface-opened',other)
    return () => {document.removeEventListener('pointerdown', outside);window.removeEventListener('nexus:surface-opened',other)}
  }, [open])
  const triggerDisabled=contentDisabled??disabled
  useEffect(() => {if (triggerDisabled) setOpen(false)}, [triggerDisabled])
  const installed = plugins.filter(p => !p.local && p.source !== 'skill-import')
  const items = installed.filter(p => (p.name + ' ' + p.description).toLowerCase().includes(query.trim().toLowerCase()))
  return <div className="plugin-picker" ref={root} onKeyDown={event => {
    if (!open) return
    if (event.key === 'Escape') {event.preventDefault(); event.stopPropagation(); close()}
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      const buttons = [...(root.current?.querySelectorAll<HTMLButtonElement>('[data-picker-action]:not(:disabled)') || [])]
      if (!buttons.length) return
      event.preventDefault()
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement)
      const next = current < 0 ? event.key === 'ArrowDown' ? 0 : buttons.length - 1 : (current + (event.key === 'ArrowDown' ? 1 : -1) + buttons.length) % buttons.length
      buttons[next]?.focus()
    }
    if (event.key === 'Tab') {
      // Close when keyboard focus leaves the popover, while retaining normal Tab order.
      requestAnimationFrame(() => {if (!root.current?.contains(document.activeElement)) setOpen(false)})
    }
  }}>
    <button ref={trigger} type="button" className="tool-button tool-button--add" aria-label="添加内容" aria-haspopup="dialog" aria-expanded={open} disabled={triggerDisabled} onClick={() => {
      if (open) {close(); return}
      setQuery(''); onRefresh(); setOpen(true)
    }}><Plus size={19}/></button>
    {open ? <div ref={popover} className="plugin-picker-popover" style={position} role="dialog" aria-label="添加内容">
      {!query.trim()?<div className="composer-add-actions">
        {onAttachLocal?<button type="button" data-picker-action onClick={()=>{close();onAttachLocal()}}><FilePlus2 size={16}/>添加附件</button>:null}
        {onAttachProject?<button type="button" data-picker-action onClick={()=>{close();onAttachProject()}}><FolderOpen size={16}/>选择项目附件</button>:null}
        {onMedia?<button type="button" data-picker-action onClick={()=>{close();onMedia()}}><ImagePlus size={16}/>语音与图片</button>:null}
      </div>:null}
      <label className="plugin-picker-search"><Search size={16}/><input ref={search} aria-label="搜索插件" placeholder="搜索插件…" value={query} onChange={e => setQuery(e.target.value)}/></label>
      <div className="plugin-picker-heading">插件</div>
      <div className="plugin-picker-list" aria-busy={loading}>
        {loading ? <p role="status">正在加载插件…</p> : error ? <div className="plugin-picker-error"><p role="alert">{error}</p><button type="button" data-picker-action onClick={onRefresh}>重试</button></div> : items.length ? items.map(plugin => {
          const added = selected.some(p => p.id === plugin.id)
          const available = plugin.enabled && plugin.ready
          return <button key={plugin.id} type="button" data-picker-action disabled={!available||disabled} aria-label={`选择插件：${plugin.name}`} onClick={() => {onSelect(plugin); setOpen(false)}}>
            <Package size={17}/><span><strong>{plugin.name}</strong><small>{!plugin.enabled ? '已停用' : !plugin.ready ? '待连接' : plugin.description}</small></span>{added ? <Check size={16} aria-label="已选择"/> : null}
          </button>
        }) : <p role="status">{query.trim() ? '没有匹配的插件' : '暂无已安装的插件'}</p>}
      </div>
      <button type="button" data-picker-action className="plugin-picker-manage" onClick={() => {setOpen(false); onManage()}}>管理插件</button>
      {onCleanup?<button type="button" data-picker-action className="plugin-picker-manage" onClick={()=>{close();onCleanup()}}><Trash2 size={14}/>清理旧快照</button>:null}
    </div> : null}
  </div>
}
