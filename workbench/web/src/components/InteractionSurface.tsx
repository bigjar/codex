import {useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode} from 'react'
import {createPortal} from 'react-dom'
import {ChevronRight,X} from 'lucide-react'

const openedEvent = 'nexus:surface-opened'

export type MenuAction = {id: string; label: string; detail?: string; icon?: ReactNode; disabled?: boolean; checked?: boolean; type?:'checkbox'|'radio'; separator?: boolean; submenu?:MenuAction[]; onSelect: () => void}

/** One anchored menu, with the same keyboard and dismissal behavior everywhere. */
export function ActionMenu({label, children, actions, className = '', disabled = false}: {label: string; children: ReactNode; actions: MenuAction[]; className?: string; disabled?: boolean}) {
  const id = useId(), [open, setOpen] = useState(false), [position, setPosition] = useState({top: 0, left: 0})
  const trigger = useRef<HTMLButtonElement>(null), menu = useRef<HTMLDivElement>(null)
  const [submenuId,setSubmenuId]=useState<string|null>(null),[submenuPosition,setSubmenuPosition]=useState({top:0,left:0}),submenu=useRef<HTMLDivElement>(null),submenuFocus=useRef(false),submenuOwner=useRef<HTMLButtonElement|null>(null)
  const close = (restore = false) => {setOpen(false);setSubmenuId(null); if (restore) trigger.current?.focus({preventScroll: true})}
  const nested=actions.find(action=>action.id===submenuId)?.submenu
  useLayoutEffect(()=>{if(!nested||!submenu.current||!submenuOwner.current)return;const owner=submenuOwner.current.getBoundingClientRect(),bounds=submenu.current.getBoundingClientRect();setSubmenuPosition({top:Math.max(8,Math.min(owner.top,innerHeight-bounds.height-8)),left:owner.right+bounds.width+6<innerWidth?owner.right+4:Math.max(8,owner.left-bounds.width-4)});if(submenuFocus.current){submenu.current.querySelector<HTMLButtonElement>('[role^=menuitem]:not(:disabled)')?.focus();submenuFocus.current=false}},[submenuId])
  useLayoutEffect(() => {
    if (!open) return
    const place = () => {
      const anchor = trigger.current?.getBoundingClientRect(), popup = menu.current?.getBoundingClientRect()
      if (!anchor || !popup) return
      const below = anchor.bottom + 6, top = below + popup.height <= window.innerHeight - 12 ? below : Math.max(12, anchor.top - popup.height - 6)
      setPosition({top, left: Math.max(12, Math.min(anchor.right - popup.width, window.innerWidth - popup.width - 12))})
    }
    place(); window.addEventListener('resize', place); window.addEventListener('scroll', place, true)
    return () => {window.removeEventListener('resize', place); window.removeEventListener('scroll', place, true)}
  }, [open])
  useEffect(() => {
    if (!open) return
    window.dispatchEvent(new CustomEvent(openedEvent, {detail: id}))
    menu.current?.querySelector<HTMLButtonElement>('[role^="menuitem"]:not(:disabled)')?.focus({preventScroll: true})
    const outside = (event: PointerEvent) => {if (!menu.current?.contains(event.target as Node) && !submenu.current?.contains(event.target as Node) && !trigger.current?.contains(event.target as Node)) close()}
    const other = (event: Event) => {if ((event as CustomEvent).detail !== id) close()}
    document.addEventListener('pointerdown', outside); window.addEventListener(openedEvent, other)
    return () => {document.removeEventListener('pointerdown', outside); window.removeEventListener(openedEvent, other)}
  }, [open, id])
  useEffect(() => {if (disabled) setOpen(false)}, [disabled])
  return <>
    <button ref={trigger} type="button" className={className} aria-label={label} title={label} aria-haspopup="menu" aria-expanded={open} aria-controls={open ? id : undefined} disabled={disabled} onClick={() => setOpen(value => !value)}>{children}</button>
    {open ? createPortal(<div ref={menu} id={id} className="surface-menu" role="menu" aria-label={label} style={position} onKeyDown={event => {
      if (event.key === 'Escape') {event.preventDefault(); event.stopPropagation(); close(true); return}
      if (event.key === 'Tab') {close(); return}
      if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return
      event.preventDefault()
      const items = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role^="menuitem"]:not(:disabled)')], current = items.indexOf(document.activeElement as HTMLButtonElement)
      const index = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : (current + (event.key === 'ArrowUp' ? -1 : 1) + items.length) % items.length
      items[index]?.focus()
    }}>{actions.map(action => <div key={action.id}>{action.separator ? <div className="surface-menu-separator" role="separator"/> : null}<button type="button" role={action.checked === undefined ? 'menuitem' : action.type==='checkbox'?'menuitemcheckbox':'menuitemradio'} aria-checked={action.checked} disabled={action.disabled} aria-haspopup={action.submenu?'menu':undefined} aria-expanded={action.submenu?submenuId===action.id:undefined} onPointerEnter={event=>{if(action.submenu){submenuOwner.current=event.currentTarget;setSubmenuId(action.id)}}} onKeyDown={event=>{if(action.submenu&&event.key==='ArrowRight'){event.preventDefault();event.stopPropagation();submenuOwner.current=event.currentTarget;submenuFocus.current=true;setSubmenuId(action.id)}}} onClick={event => {if(action.submenu){submenuOwner.current=event.currentTarget;submenuFocus.current=true;setSubmenuId(action.id);return}close(true); action.onSelect()}}>{action.icon ? <span className="surface-menu-icon">{action.icon}</span> : null}<span className="surface-menu-label">{action.label}{action.detail?<small>{action.detail}</small>:null}</span>{action.submenu?<ChevronRight size={14}/>:action.checked ? <span aria-hidden="true" className="surface-menu-check">✓</span> : null}</button></div>)}</div>, document.body) : null}
    {open&&nested?createPortal(<div className="surface-menu surface-submenu" role="menu" aria-label={actions.find(action=>action.id===submenuId)?.label} ref={submenu} style={submenuPosition} onKeyDown={event=>{if(event.key==='Escape'||event.key==='ArrowLeft'){event.preventDefault();event.stopPropagation();setSubmenuId(null);submenuOwner.current?.focus();return}if(event.key==='Tab'){close();return}if(['ArrowDown','ArrowUp','Home','End'].includes(event.key)){event.preventDefault();const items=[...event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')],at=items.indexOf(document.activeElement as HTMLButtonElement);items[event.key==='Home'?0:event.key==='End'?items.length-1:(at+(event.key==='ArrowUp'?-1:1)+items.length)%items.length]?.focus()}}}>{nested.map(action=><button key={action.id} type="button" role={action.checked===undefined?'menuitem':'menuitemradio'} aria-checked={action.checked} disabled={action.disabled} onClick={()=>{close(true);action.onSelect()}}><span className="surface-menu-label">{action.label}{action.detail?<small>{action.detail}</small>:null}</span>{action.checked?<span className="surface-menu-check">✓</span>:null}</button>)}</div>,document.body):null}
  </>
}

/** Closed dialogs remain mounted, so hiding a settings panel cannot discard a draft. */
export function DialogSurface({open, title, onClose, busy = false, children, className = '', closeLabel='关闭'}: {open: boolean; title: string; onClose: () => void; busy?: boolean; children: ReactNode; className?: string; closeLabel?:string}) {
  const dialog = useRef<HTMLDialogElement>(null), restore = useRef<HTMLElement | null>(null), titleId = useId()
  useEffect(() => {
    const element = dialog.current
    if (!element) return
    if (open && !element.open) {
      restore.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
      window.dispatchEvent(new CustomEvent(openedEvent, {detail: titleId}))
      element.showModal()
    } else if (!open && element.open) {
      element.close()
      if (restore.current?.isConnected) restore.current.focus({preventScroll: true})
    }
  }, [open, titleId])
  useEffect(() => () => {dialog.current?.close(); if (restore.current?.isConnected) restore.current.focus({preventScroll: true})}, [])
  return createPortal(<dialog ref={dialog} className={`surface-dialog ${className}`} aria-labelledby={titleId} onCancel={event => {event.preventDefault(); if (!busy) onClose()}} onClick={event => {
    if (event.target !== event.currentTarget || busy) return
    const bounds = event.currentTarget.getBoundingClientRect()
    if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) onClose()
  }}><header className="surface-dialog-header"><h2 id={titleId}>{title}</h2><button type="button" className="icon-button" aria-label={closeLabel} disabled={busy} onClick={onClose}><X size={18}/></button></header>{children}</dialog>, document.body)
}
