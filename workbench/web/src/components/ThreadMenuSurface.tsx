import {useId, useLayoutEffect, useRef, useState, type KeyboardEvent} from 'react'
import {createPortal} from 'react-dom'
import {Archive, Check, ChevronRight, Copy, Eye, Folder, GitBranch, List, Pencil, Pin, PinOff, Plus, Share2, SquareArrowOutUpRight, Trash2, PanelsTopLeft} from 'lucide-react'
import './ThreadMenuSurface.css'

export type ThreadMenuItem = {
  id: string
  label: string
  icon?: 'pencil'|'pin'|'unpin'|'eye'|'folder'|'list'|'branch'|'share'|'copy'|'window'|'open'|'archive'|'trash'|'check'|'new'
  accelerator?: string
  enabled?: boolean
  checked?: boolean
  type?: 'normal'|'checkbox'|'separator'
  submenu?: ThreadMenuItem[]
}
/** IPC wire data deliberately omits display-only separator labels. */
export type NativeThreadMenuItem = {id:string;type:'separator'} | (Omit<ThreadMenuItem,'type'|'submenu'> & {type?:'normal'|'checkbox';submenu?:NativeThreadMenuItem[]})
function nativeItems(items:ThreadMenuItem[]):NativeThreadMenuItem[]{
  return items.map(item=>item.type==='separator'?{id:item.id,type:'separator'}:{
    id:item.id,label:item.label,
    ...(item.type!==undefined?{type:item.type}:{}),
    ...(item.icon!==undefined?{icon:item.icon}:{}),
    ...(item.accelerator!==undefined?{accelerator:item.accelerator}:{}),
    ...(item.enabled!==undefined?{enabled:item.enabled}:{}),
    ...(item.checked!==undefined?{checked:item.checked}:{}),
    ...(item.submenu!==undefined?{submenu:nativeItems(item.submenu)}:{}),
  })
}
export type ThreadMenuRequest = {items:ThreadMenuItem[];x:number;y:number;returnFocus:HTMLElement;token:number}
type Props = {request:ThreadMenuRequest|null;onSelect:(id:string)=>void;onClose:()=>void}
type Point = {left:number;top:number}
type Bridge = {showThreadMenu?:(request:{items:NativeThreadMenuItem[];x?:number;y?:number})=>Promise<string|null>;cancelThreadMenu?:()=>Promise<void>}
const openedEvent='nexus:surface-opened'
const icons={pencil:Pencil,pin:Pin,unpin:PinOff,eye:Eye,folder:Folder,list:List,branch:GitBranch,share:Share2,copy:Copy,window:PanelsTopLeft,open:SquareArrowOutUpRight,archive:Archive,trash:Trash2,check:Check,new:Plus}
const selectable=(item:ThreadMenuItem)=>item.type!=='separator'&&item.enabled!==false
function selectedLeaf(items:ThreadMenuItem[],id:string):ThreadMenuItem|undefined {
  for(const item of items){if(!selectable(item))continue;if(item.submenu){const found=selectedLeaf(item.submenu,id);if(found)return found}else if(item.id===id)return item}
}
function shortcut(value:string,mac:boolean){
  if(!mac)return value.replace(/CmdOrCtrl|CommandOrControl/g,'Ctrl').replace(/Command|Cmd/g,'Meta')
  return value.split('+').map(key=>({Alt:'⌥',Option:'⌥',Shift:'⇧',Control:'⌃',Ctrl:'⌃',CmdOrCtrl:'⌘',CommandOrControl:'⌘',Command:'⌘',Cmd:'⌘',Meta:'⌘'}[key]??key)).join('')
}

/** Native Electron menus and an accessible browser fallback share the same data.
 * A request token owns every callback, including late native popup results. */
export function ThreadMenuSurface({request,onSelect,onClose}:Props){
  const id=useId(),latest=useRef({request,onSelect,onClose});latest.current={request,onSelect,onClose}
  const layer=useRef<HTMLDivElement>(null),panels=useRef<(HTMLDivElement|null)[]>([])
  const session=useRef<{token:number;close:(restore?:boolean)=>void;select:(id:string)=>void}|null>(null)
  const [nativeFailed,setNativeFailed]=useState<number|null>(null)
  const [navigation,setNavigation]=useState<{token:number;path:number[];active:number[]}>({token:-1,path:[],active:[]})
  const [placement,setPlacement]=useState<{token:number;points:Point[]}>({token:-1,points:[]})
  const hoverTimer=useRef<ReturnType<typeof setTimeout>|undefined>(undefined),focusFrame=useRef(0)
  const pendingFocus=useRef<{depth:number;index:number}|null>(null)
  const pointer=useRef<{x:number;y:number;previousX:number;previousY:number}>({x:0,y:0,previousX:0,previousY:0})
  const typeahead=useRef({text:'',at:0,depth:0})
  const bridge=window.workbenchDesktop as (typeof window.workbenchDesktop & Bridge)
  const native=!!bridge?.showThreadMenu&&nativeFailed!==request?.token
  const path=navigation.token===request?.token?navigation.path:[]
  const active=navigation.token===request?.token?navigation.active:[]
  const levels:{items:ThreadMenuItem[];label:string}[]=request?[{items:request.items,label:'聊天操作'}]:[]
  for(let depth=0;depth<path.length;depth++){const item=levels[depth]?.items[path[depth]];if(!item?.submenu?.length||!selectable(item))break;levels.push({items:item.submenu,label:item.label})}
  const clearHover=()=>{clearTimeout(hoverTimer.current);hoverTimer.current=undefined}
  const focusAt=(depth:number,index:number)=>{
    pendingFocus.current={depth,index}
    const node=panels.current[depth]?.querySelector<HTMLButtonElement>(`button[data-menu-index="${index}"]`)
    if(node&&getComputedStyle(node).visibility!=='hidden'){pendingFocus.current=null;node.focus({preventScroll:true})}
  }
  const changePath=(depth:number,index:number,open:boolean,focusChild=false)=>{
    if(!request)return
    clearHover()
    setNavigation(previous=>{const current=previous.token===request.token?previous:{token:request.token,path:[],active:[]};return{token:request.token,path:open?[...current.path.slice(0,depth),index]:current.path.slice(0,depth),active:[...current.active.slice(0,depth),index]}})
    if(focusChild){const first=levels[depth]?.items[index].submenu?.findIndex(selectable)??-1;if(first>=0)pendingFocus.current={depth:depth+1,index:first}}
  }
  const hover=(depth:number,index:number)=>{
    if(!request)return
    const item=levels[depth].items[index]
    if(!selectable(item))return
    clearHover();focusAt(depth,index)
    setNavigation(previous=>({...previous,token:request.token,active:[...active.slice(0,depth),index]}))
    // Keep the old submenu open while the pointer travels diagonally into it.
    const child=panels.current[depth+1]?.getBoundingClientRect(),p=pointer.current
    const towardChild=child&&(child.left>p.previousX?p.x>p.previousX:p.x<p.previousX)&&p.y>=child.top-40&&p.y<=child.bottom+40
    hoverTimer.current=setTimeout(()=>{if(latest.current.request?.token===request.token)changePath(depth,index,!!item.submenu?.length)},towardChild?280:110)
  }

  useLayoutEffect(()=>{
    if(!request)return
    const owned=request,token=owned.token;let closed=false,nativePending=false
    clearHover();typeahead.current={text:'',at:0,depth:0}
    const restore=()=>{if(owned.returnFocus.isConnected)owned.returnFocus.focus({preventScroll:true})}
    const close=(restoreFocus=true)=>{
      if(closed)return
      closed=true;clearHover();cancelAnimationFrame(focusFrame.current)
      if(nativePending)void bridge?.cancelThreadMenu?.().catch(()=>{})
      if(restoreFocus)restore()
      if(latest.current.request?.token===token)latest.current.onClose()
    }
    const select=(itemId:string)=>{
      if(closed||latest.current.request?.token!==token||!selectedLeaf(owned.items,itemId))return
      const callback=latest.current.onSelect
      close(true);callback(itemId)
    }
    session.current={token,close,select}
    const outside=(event:PointerEvent)=>{if(!layer.current?.contains(event.target as Node))close(false)}
    const context=(event:MouseEvent)=>{if(!layer.current?.contains(event.target as Node))close(false)}
    const scroll=(event:Event)=>{
      const target=event.target
      if(target instanceof Element&&layer.current?.contains(target)){
        const menu=target.closest<HTMLElement>('.thread-context-menu'),depth=Number(menu?.dataset.menuDepth)
        if(Number.isInteger(depth))setNavigation(previous=>({...previous,path:previous.path.slice(0,depth)}))
        return
      }
      close(false)
    }
    const resize=()=>close(true)
    const key=(event:globalThis.KeyboardEvent)=>{
      if(event.key==='Escape'){event.preventDefault();event.stopPropagation();close(true)}
    }
    const other=(event:Event)=>{if((event as CustomEvent).detail!==id)close(false)}
    const moved=(event:PointerEvent)=>{const p=pointer.current;pointer.current={x:event.clientX,y:event.clientY,previousX:p.x,previousY:p.y}}
    window.dispatchEvent(new CustomEvent(openedEvent,{detail:id}))
    document.addEventListener('pointerdown',outside,true);document.addEventListener('contextmenu',context,true)
    document.addEventListener('keydown',key,true);document.addEventListener('scroll',scroll,true)
    document.addEventListener('pointermove',moved,{passive:true});window.addEventListener('resize',resize);window.addEventListener(openedEvent,other)
    if(native){
      nativePending=true
      // A native popup may blur its renderer. Its close result owns dismissal.
      Promise.resolve().then(()=>bridge!.showThreadMenu!({items:nativeItems(owned.items),x:Math.round(owned.x),y:Math.round(owned.y)})).then(result=>{
        nativePending=false
        if(closed||latest.current.request?.token!==token)return
        if(result)select(result);else close(true)
      }).catch(()=>{nativePending=false;if(!closed&&latest.current.request?.token===token)setNativeFailed(token)})
    }else{
      setNavigation({token,path:[],active:[]})
      const first=owned.items.findIndex(selectable)
      if(first>=0){pendingFocus.current={depth:0,index:first};focusFrame.current=requestAnimationFrame(()=>{if(!closed)focusAt(0,first)})}
    }
    return()=>{
      closed=true;clearHover();cancelAnimationFrame(focusFrame.current)
      document.removeEventListener('pointerdown',outside,true);document.removeEventListener('contextmenu',context,true)
      document.removeEventListener('keydown',key,true);document.removeEventListener('scroll',scroll,true)
      document.removeEventListener('pointermove',moved);window.removeEventListener('resize',resize);window.removeEventListener(openedEvent,other)
      if(nativePending)void bridge?.cancelThreadMenu?.().catch(()=>{})
      if(session.current?.token===token)session.current=null
      if((latest.current.request===null||latest.current.request?.token===token)&&layer.current?.contains(document.activeElement))restore()
    }
    // A token identifies immutable menu data. Callback prop changes do not reopen it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  },[request?.token,native,id])

  useLayoutEffect(()=>{
    if(!request||native)return
    const points:Point[]=[],edge=8
    for(let depth=0;depth<levels.length;depth++){
      const panel=panels.current[depth];if(!panel)continue
      const rect=panel.getBoundingClientRect(),maxLeft=Math.max(edge,window.innerWidth-rect.width-edge),maxTop=Math.max(edge,window.innerHeight-rect.height-edge)
      if(depth===0)points.push({left:Math.max(edge,Math.min(request.x,maxLeft)),top:Math.max(edge,Math.min(request.y,maxTop))})
      else{
        const parent=panels.current[depth-1],button=parent?.querySelector<HTMLButtonElement>(`button[data-menu-index="${path[depth-1]}"]`)
        if(!parent||!button)break
        const parentRect=parent.getBoundingClientRect(),buttonRect=button.getBoundingClientRect(),origin=points[depth-1]
        const right=origin.left+parentRect.width+3,left=right+rect.width<=window.innerWidth-edge?right:origin.left-rect.width-3
        points.push({left:Math.max(edge,Math.min(left,maxLeft)),top:Math.max(edge,Math.min(origin.top+buttonRect.top-parentRect.top-5,maxTop))})
      }
    }
    setPlacement({token:request.token,points})
    const pending=pendingFocus.current
    if(pending){cancelAnimationFrame(focusFrame.current);focusFrame.current=requestAnimationFrame(()=>{if(latest.current.request?.token===request.token)focusAt(pending.depth,pending.index)})}
    // The panel tree and dimensions change only with the immutable request/path.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  },[request?.token,native,path.join(',')])

  const keyDown=(event:KeyboardEvent<HTMLDivElement>,depth:number)=>{
    if(!request||event.nativeEvent.isComposing)return
    const items=levels[depth].items,enabled=items.map((item,index)=>selectable(item)?index:-1).filter(index=>index>=0)
    if(!enabled.length)return
    const focused=(event.target as HTMLElement).closest<HTMLButtonElement>('button[data-menu-index]'),current=focused?Number(focused.dataset.menuIndex):active[depth]??enabled[0]
    const move=(index:number)=>{clearHover();setNavigation(previous=>({token:request.token,path:previous.path.slice(0,depth),active:[...active.slice(0,depth),index]}));focusAt(depth,index)}
    if(['ArrowDown','ArrowUp','Home','End'].includes(event.key)){
      event.preventDefault();const at=enabled.indexOf(current),index=event.key==='Home'?enabled[0]:event.key==='End'?enabled.at(-1)!:enabled[(at+(event.key==='ArrowUp'?-1:1)+enabled.length)%enabled.length];move(index);return
    }
    if(event.key==='ArrowLeft'&&depth>0){event.preventDefault();clearHover();setNavigation(previous=>({...previous,path:previous.path.slice(0,depth-1)}));focusAt(depth-1,path[depth-1]);return}
    if(event.key==='ArrowRight'||event.key==='Enter'||event.key===' '){
      event.preventDefault();const item=items[current];if(!item||!selectable(item))return
      if(item.submenu?.length)changePath(depth,current,true,true)
      else if(event.key!=='ArrowRight')session.current?.select(item.id)
      return
    }
    if(event.key==='Tab'){session.current?.close(true);return}
    if(event.key.length===1&&!event.altKey&&!event.ctrlKey&&!event.metaKey){
      const now=Date.now(),previous=typeahead.current,text=previous.depth===depth&&now-previous.at<650?previous.text+event.key:event.key
      typeahead.current={text,at:now,depth}
      const query=([...text].every(character=>character===event.key)?event.key:text).toLocaleLowerCase(),ordered=[...enabled.filter(index=>index>current),...enabled.filter(index=>index<=current)],match=ordered.find(index=>items[index].label.toLocaleLowerCase().startsWith(query))
      if(match!==undefined){event.preventDefault();move(match)}
    }
  }
  if(!request||native)return null
  const mac=/Mac|iPhone|iPad/.test(navigator.platform)
  return createPortal(<div ref={layer} className="thread-context-layer" onContextMenu={event=>event.preventDefault()}>{levels.map(({items,label},depth)=>{
    const point=placement.token===request.token?placement.points[depth]:undefined
    return <div key={depth} ref={node=>{panels.current[depth]=node}} id={`${id}-${depth}`} className="thread-context-menu" role="menu" aria-label={label} data-menu-depth={depth} style={{left:point?.left??0,top:point?.top??0,visibility:point?'visible':'hidden'}} onPointerEnter={clearHover} onKeyDown={event=>keyDown(event,depth)}>
      {items.map((item,index)=>{
        if(item.type==='separator')return <div key={item.id} role="separator" className="thread-context-separator"/>
        const Icon=item.icon?icons[item.icon]:undefined,expanded=path[depth]===index&&!!item.submenu?.length
        return <button key={item.id} type="button" aria-label={item.label} aria-keyshortcuts={item.accelerator?.replace(/CmdOrCtrl|CommandOrControl/g,mac?'Meta':'Control').replace(/Cmd|Command/g,'Meta').replace(/Ctrl/g,'Control')} role={item.type==='checkbox'||item.checked!==undefined?'menuitemcheckbox':'menuitem'} aria-checked={item.type==='checkbox'||item.checked!==undefined?!!item.checked:undefined} aria-haspopup={item.submenu?.length?'menu':undefined} aria-expanded={item.submenu?.length?expanded:undefined} aria-controls={expanded?`${id}-${depth+1}`:undefined} disabled={item.enabled===false} tabIndex={(active[depth]??items.findIndex(selectable))===index?0:-1} data-menu-index={index} data-expanded={expanded||undefined} onPointerEnter={event=>{if(event.pointerType!=='touch')hover(depth,index)}} onClick={()=>{if(item.submenu?.length)changePath(depth,index,true,true);else session.current?.select(item.id)}}>
          <span className="thread-context-icon" aria-hidden="true">{item.checked?<Check size={16}/>:Icon?<Icon size={16} strokeWidth={1.6}/>:null}</span><span className="thread-context-label">{item.label}</span>{item.submenu?.length?<ChevronRight className="thread-context-chevron" size={14} aria-hidden="true"/>:item.accelerator?<kbd aria-hidden="true">{shortcut(item.accelerator,mac)}</kbd>:null}
        </button>
      })}
    </div>
  })}</div>,document.body)
}
