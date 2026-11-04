// Preserve a manually toggled control in our own conversation viewport.
// Static provenance and the deliberately narrower host binding are recorded in
// analysis/conversation-replay-alignment-20261031/timeline-anchor-source.md.
type AnchorLock = {isAlive:()=>boolean;cancel:()=>void}
const locks=new WeakMap<HTMLElement,AnchorLock>()
const holdMs=350
export const TIMELINE_ANCHOR_RELEASED='conversation-anchor-released'

export function releaseTimelineAnchor(container:HTMLElement|null){
  if(container)locks.get(container)?.cancel()
}

export function isTimelineAnchorLocked(container:HTMLElement|null){
  const lock=container?locks.get(container):undefined
  if(!lock)return false
  if(!lock.isAlive()){lock.cancel();return false}
  return true
}

export function preserveTimelineAnchor(anchor:HTMLElement|null,triggerEvent?:Event):()=>void{
  const container=anchor?.closest<HTMLElement>('#conversation-viewport')
  const view=anchor?.ownerDocument.defaultView
  if(!anchor||!container||!view||!anchor.isConnected||!anchor.getClientRects().length)return()=>{}
  releaseTimelineAnchor(container)
  const target=anchor,viewport=container,owner=view,document=anchor.ownerDocument,top=anchor.getBoundingClientRect().top
  const deadline=owner.performance.now()+holdMs,controller=new AbortController()
  let active=true,frame:number|null=null,timeout:number|undefined,observer:ResizeObserver|null=null
  const isAlive=()=>active&&owner.performance.now()<deadline&&target.isConnected&&viewport.isConnected&&target.closest('#conversation-viewport')===viewport&&target.getClientRects().length>0
  function cancel(){
    if(!active)return
    active=false
    if(frame!==null)owner.cancelAnimationFrame(frame)
    if(timeout!==undefined)owner.clearTimeout(timeout)
    observer?.disconnect()
    controller.abort()
    if(locks.get(viewport)===lock){
      locks.delete(viewport)
      // The content can now be much taller. Let the view reassess whether it
      // is still near the bottom before its next streamed layout update.
      if(viewport.isConnected)viewport.dispatchEvent(new Event(TIMELINE_ANCHOR_RELEASED))
    }
  }
  function schedule(){if(active&&frame===null)frame=owner.requestAnimationFrame(adjust)}
  function adjust(){
    frame=null
    if(!isAlive()){cancel();return}
    // CSS scroll positions may be fractional; compensate to a physical pixel.
    const scale=Math.max(1,owner.devicePixelRatio||1)
    const delta=Math.round((target.getBoundingClientRect().top-top)*scale)/scale
    if(delta)viewport.scrollTop+=delta
    schedule()
  }
  const lock:AnchorLock={isAlive,cancel}
  locks.set(viewport,lock)
  const interrupted=(event:Event)=>{if(event!==triggerEvent)cancel()}
  for(const type of ['wheel','touchmove','pointerdown','keydown'])viewport.addEventListener(type,interrupted,{capture:true,passive:true,signal:controller.signal})
  owner.addEventListener('pagehide',cancel,{once:true,signal:controller.signal})
  document.addEventListener('visibilitychange',()=>{if(document.hidden)cancel()},{signal:controller.signal})
  if(typeof ResizeObserver==='function'){
    observer=new ResizeObserver(schedule)
    observer.observe(target.closest('.conversation-segments')??target.closest('details')??target)
  }
  timeout=owner.setTimeout(cancel,holdMs)
  schedule()
  return cancel
}
