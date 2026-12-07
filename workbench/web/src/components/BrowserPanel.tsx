import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import {ProjectUploadPicker} from './ProjectUploadPicker'
import {BrowserExtensionConnection} from './BrowserExtensionConnection'
import {ImageSearchPanel} from './ImageSearchPanel'
import {rememberBrowserSite} from '../lib/browser-launcher'
import { ArrowLeft, ArrowRight, Globe, Hand, LoaderCircle, Maximize2, Minimize2, RefreshCw, X } from 'lucide-react'

type Download={id:string;name:string;status:'receiving'|'ready'|'failed';size?:number;error?:string}
type View = {open:boolean;busy?:boolean;manual?:boolean;profile_persistent?:boolean;external?:{endpoint:string;selected_tab_only:boolean};downloads?:Download[];url?:string;title?:string;view_id?:string;width?:number;height?:number;image?:string;frame_seq?:number;tab_id?:string;tabs?:{tab_id:string;title:string;url:string;active:boolean}[];uploads?:{index:number;label:string;multiple:boolean;accept:string;disabled:boolean}[]}
type Frame = {src:string;id:string;sequence:number;width:number;height:number}

export function BrowserPanel({threadId,workspaceId,running,onClose,onInputBusy,supportsImages,onReference,expanded:controlledExpanded,onExpandedChange,visible=true}: {threadId:string|null;workspaceId:string;running:boolean;onClose:()=>void;onInputBusy:(busy:boolean)=>void;supportsImages:boolean;onReference:(text:string,attachments?:{id:string}[])=>void;expanded?:boolean;onExpandedChange?:(expanded:boolean)=>void;visible?:boolean}) {
  const [uploadOpen,setUploadOpen]=useState(false)
  const [view,setView]=useState<View>({open:false})
  const [frame,setFrame]=useState<Frame>()
  const [paintedViewId,setPaintedViewId]=useState<string>()
  const [address,setAddress]=useState('')
  const [text,setText]=useState('')
  const [manual,setManual]=useState(false)
  const [downloadsOpen,setDownloadsOpen]=useState(false)
  const [externalOpen,setExternalOpen]=useState(false),[endpoint,setEndpoint]=useState('http://127.0.0.1:9222'),[externalTabs,setExternalTabs]=useState<{candidate_id:string;title:string;url:string}[]>([])
  const [localExpanded,setLocalExpanded]=useState(false)
  const expanded=controlledExpanded??localExpanded
  const setExpanded=(value:boolean)=>{if(onExpandedChange)onExpandedChange(value);else setLocalExpanded(value)}
  const [busy,setBusy]=useState(false)
  const [error,setError]=useState('')
  const [connected,setConnected]=useState(true)
  const alive=useRef(true)
  const inputBusy=useRef(false)
  const painted=useRef<Frame | undefined>(undefined)
  const imageRef=useRef<HTMLImageElement>(null)
  const screenRef=useRef<HTMLDivElement>(null)
  const errorKind=useRef<'input'|'connection'|undefined>(undefined)
  const refreshRef=useRef<()=>void>(()=>{})
  const locked=!visible || running || Boolean(view.busy) || busy || !connected
  const canControl=manual && !locked

  useEffect(()=>{if((running || view.busy)&&!view.manual)setManual(false)},[running,view.busy,view.manual])
  useEffect(()=>{
    alive.current=true
    let disposed=false, timer:number|undefined, after:number|undefined, request:AbortController|undefined, requestVersion=0,tabId:string|undefined,lastSite:string|undefined
    const poll=async()=>{
      if(disposed || !visible || !threadId || document.visibilityState!=='visible')return
      const version=++requestVersion
      const controller=new AbortController();request=controller
      try {
        const query=new URLSearchParams({workspace_id:workspaceId,...(after===undefined?{}:{after:String(after),...(tabId?{tab_id:tabId}:{})})})
        const response=await fetch(`/api/browser/${encodeURIComponent(threadId)}?${query}`,{signal:controller.signal,cache:'no-store'})
        const payload=await response.json()
        if(!response.ok || !payload.ok)throw Error(payload.detail ?? payload.error ?? '无法读取浏览器画面')
        if(disposed || version!==requestVersion)return
        const next=payload.result as View
        if(next.open&&next.url&&!next.external){
          const site=JSON.stringify([next.url,next.title])
          if(site!==lastSite){rememberBrowserSite(workspaceId,threadId,next.url,next.title);lastSite=site}
        }
        if(tabId && next.tab_id!==tabId){after=undefined;setFrame(undefined);painted.current=undefined}
        setConnected(true);setView(next);tabId=next.tab_id
        if(next.open&&typeof next.manual==='boolean')setManual(next.manual)
        if(errorKind.current==='connection'){setError('');errorKind.current=undefined}
        if(!next.open){setFrame(undefined);painted.current=undefined;after=undefined;if(document.activeElement?.getAttribute('aria-label')!=='浏览器地址')setAddress('')}
        else if(next.image && next.view_id && next.width && next.height){
          setFrame({src:`data:image/jpeg;base64,${next.image}`,id:next.view_id,sequence:next.frame_seq!,width:next.width,height:next.height});after=next.frame_seq
        }
        if(next.url)setAddress(current=>document.activeElement?.getAttribute('aria-label')==='浏览器地址'?current:next.url!)
      } catch(caught) {if(!disposed && version===requestVersion && !controller.signal.aborted){errorKind.current='connection';setConnected(false);setFrame(undefined);painted.current=undefined;setError(caught instanceof Error?caught.message:'浏览器连接中断')}}
      finally {if(!disposed && version===requestVersion)timer=window.setTimeout(poll,250)}
    }
    const wake=()=>{
      after=undefined
      if(timer!==undefined)clearTimeout(timer)
      requestVersion++
      request?.abort()
      void poll()
    }
    refreshRef.current=wake
    const visibility=()=>{if(document.visibilityState==='visible')wake();else{requestVersion++;if(timer!==undefined)clearTimeout(timer);request?.abort()}}
    document.addEventListener('visibilitychange',visibility)
    void poll()
    return()=>{disposed=true;alive.current=false;if(timer!==undefined)clearTimeout(timer);request?.abort();document.removeEventListener('visibilitychange',visibility);onInputBusy(false)}
  },[threadId,workspaceId,onInputBusy,visible])

  async function operation(path:string,args:Record<string,unknown>={}) {
    if(!visible||!threadId||inputBusy.current)throw Error('浏览器面板未显示或操作正在进行')
    inputBusy.current=true;setBusy(true);onInputBusy(true);setError('')
    try{
      const response=await fetch(`/api/browser/${encodeURIComponent(threadId)}/${path}`,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({workspace_id:workspaceId,...args})})
      const value=await response.json()
      if(!response.ok||value.ok===false)throw Error(value.detail??value.error??'浏览器操作失败')
      return value
    }finally{inputBusy.current=false;if(alive.current){setBusy(false);onInputBusy(false);refreshRef.current()}}
  }
  async function control(){
    // A lease transition invalidates the server view. Do not expose the old
    // complete <img> as actionable while the replacement frame is loading.
    setFrame(undefined);painted.current=undefined;setPaintedViewId(undefined)
    try{const value=await operation('control',{action:manual?'release':'takeover'});if(alive.current)setManual(value.result?.manual===true)}catch(caught){if(alive.current)setError(String(caught))}
  }
  async function capture(){
    const selected=painted.current
    if(!selected||selected.id!==view.view_id)return
    try{
      const result=await operation('capture',{view_id:selected.id,frame_seq:selected.sequence})
      if(alive.current&&result.attachment?.id)onReference(`请分析我选择的浏览器截图。页面：${view.title||'网页'}（${view.url}）。`,[{id:result.attachment.id}])
      else if(alive.current)throw Error('截图附件保存未确认')
    }catch(caught){if(alive.current)setError(String(caught))}
  }
  async function download(item:Download,action:'read'|'delete'){
    try{
      const value=await operation('downloads',{action,download_id:item.id})
      if(action==='read'){
        const bytes=Uint8Array.from(atob(value.result.data),(c)=>c.charCodeAt(0)),url=URL.createObjectURL(new Blob([bytes],{type:'application/octet-stream'}))
        const link=document.createElement('a');link.href=url;link.download=value.result.download.name;link.click();setTimeout(()=>URL.revokeObjectURL(url),1000)
      }else if(alive.current)setView(current=>({...current,downloads:value.result.downloads}))
    }catch(caught){if(alive.current)setError(String(caught))}
  }
  async function clearProfile(){
    if(!window.confirm('清除此聊天浏览器的登录状态、下载记录和已保存下载？'))return
    try{await operation('profile',{action:'clear',input_id:crypto.randomUUID()});if(alive.current){setManual(false);setView({open:false});setFrame(undefined);painted.current=undefined}}catch(caught){if(alive.current)setError(String(caught))}
  }
  async function external(action:'list'|'attach'|'detach',candidate_id?:string){
    try{
      const value=await operation('external',{action,endpoint,candidate_id,input_id:crypto.randomUUID()})
      if(!alive.current)return
      if(action==='list')setExternalTabs(value.result.tabs)
      else{setExternalTabs([]);setExternalOpen(false);setManual(action==='attach');setFrame(undefined);painted.current=undefined}
    }catch(caught){if(alive.current)setError(String(caught))}
  }
  async function referenceSelection(){
    if(!painted.current||painted.current.id!==view.view_id)return
    try{
      const value=await operation('selection',{view_id:painted.current.id})
      if(alive.current&&value.attachment?.id)onReference(`请结合我选择的网页文字继续分析。来源：${view.url}`,[{id:value.attachment.id}])
      else if(alive.current)throw Error('页面选区快照保存未确认')
    }catch(caught){if(alive.current)setError(String(caught))}
  }

  async function input(action:string,args:Record<string,unknown>={}) {
    if(!threadId || inputBusy.current || locked || !manual)return false
    if(action!=='navigate'&&action!=='tab_open' && (!painted.current || painted.current.id!==view.view_id)){setError('页面正在更新，请等待新画面再操作');return false}
    inputBusy.current=true;setBusy(true);onInputBusy(true);setError('')
    try {
      const response=await fetch(`/api/browser/${encodeURIComponent(threadId)}/input`,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({workspace_id:workspaceId,input_id:crypto.randomUUID(),action,view_id:painted.current?.id,...args})})
      const payload=await response.json()
      if(!response.ok || !payload.ok)throw Error(payload.detail ?? payload.error ?? '浏览器操作失败')
      if(alive.current){painted.current=undefined;setFrame(undefined);refreshRef.current()}
      return true
    } catch(caught){if(alive.current){errorKind.current='input';setError(`${caught instanceof Error?caught.message:'浏览器操作失败'}。操作不会自动重试。`)}return false}
    finally {inputBusy.current=false;if(alive.current){setBusy(false);onInputBusy(false)}}
  }
  useEffect(()=>setUploadOpen(false),[view.tab_id,running])
  function coordinates(event:{clientX:number;clientY:number}) {
    const image=imageRef.current, current=painted.current
    if(!image || !current)return undefined
    const bounds=image.getBoundingClientRect()
    const x=Math.floor((event.clientX-bounds.left)/bounds.width*current.width)
    const y=Math.floor((event.clientY-bounds.top)/bounds.height*current.height)
    if(x<0 || y<0 || x>=current.width || y>=current.height)return undefined
    return {x,y}
  }
  const visibleFrame=frame && frame.id===view.view_id?frame:undefined
  const hasPaintedFrame=Boolean(visibleFrame&&paintedViewId===view.view_id)
  const canAct=canControl&&hasPaintedFrame
  function confirmPaintedFrame(candidate:Frame){
    const image=imageRef.current
    if(candidate.id!==view.view_id||!image?.complete||!image.naturalWidth||image.currentSrc!==candidate.src)return
    painted.current=candidate;setPaintedViewId(candidate.id)
  }
  useLayoutEffect(()=>{
    if(!visibleFrame){painted.current=undefined;setPaintedViewId(undefined);return}
    // An unchanged JPEG src does not dispatch another load event when a new
    // lease/frame ID binds those same bytes. A decoded matching image is proof.
    confirmPaintedFrame(visibleFrame)
  },[visibleFrame])
  useEffect(()=>{
    const screen=screenRef.current
    const wheel=(event:WheelEvent)=>{
      if(!canAct)return
      const point=coordinates(event)
      if(point){event.preventDefault();void input('scroll',{...point,dx:Math.max(-2000,Math.min(2000,event.deltaX)),dy:Math.max(-2000,Math.min(2000,event.deltaY))})}
    }
    screen?.addEventListener('wheel',wheel,{passive:false})
    return()=>screen?.removeEventListener('wheel',wheel)
  },[canAct,view.view_id])
  return <aside className={`browser-panel ${expanded?'browser-panel--expanded':''}`} aria-label="工作台浏览器">
    <header><Globe size={16}/><strong>{view.title || '浏览器'}</strong><button aria-label={expanded?'恢复浏览器大小':'放大浏览器'} onClick={()=>setExpanded(!expanded)}>{expanded?<Minimize2 size={15}/>:<Maximize2 size={15}/>}</button><button aria-label="关闭浏览器面板" onClick={onClose} disabled={busy}><X size={16}/></button></header>
    {view.tabs?.length?<div className="browser-tabs" aria-label="浏览器标签页">{view.tabs.map(tab=><div key={tab.tab_id} className={tab.active?'active':''}><button disabled={!canAct} aria-pressed={tab.active} title={tab.url} onClick={()=>void input('tab_select',{tab_id:tab.tab_id})}>{tab.title||'新标签页'}</button><button disabled={!canAct} aria-label={`关闭标签 ${tab.title||'新标签页'}`} onClick={()=>void input('tab_close',{tab_id:tab.tab_id})}>×</button></div>)}<button aria-label="新建浏览器标签" disabled={!canControl||view.tabs.length>=8} onClick={()=>void input('tab_open',{url:/^https?:\/\//i.test(address)?address:`https://${address}`})}>＋</button></div>:null}
    <div className="browser-controls">
      <button aria-label="浏览器后退" disabled={!canAct || !view.open} onClick={()=>void input('back')}><ArrowLeft size={15}/></button>
      <button aria-label="浏览器前进" disabled={!canAct || !view.open} onClick={()=>void input('forward')}><ArrowRight size={15}/></button>
      <button aria-label="重新加载网页" disabled={!canAct || !view.open} onClick={()=>void input('reload')}><RefreshCw size={14}/></button>
      <form onSubmit={event=>{event.preventDefault();void input('navigate',{url:/^https?:\/\//i.test(address)?address:`https://${address}`})}}><input aria-label="浏览器地址" placeholder="https://example.com" value={address} disabled={!canControl} onChange={event=>setAddress(event.target.value)}/><button disabled={!canControl || !address.trim()}>打开</button></form>
    </div>
    <div className="browser-mode"><span>{running || view.busy?'模型操作中 · 仅预览':manual?'人工接管中':'实时预览'}{busy?' · 正在操作':''}</span><button aria-pressed={manual} disabled={busy||!connected||!threadId} onClick={()=>void control()}><Hand size={13}/>{manual?'结束接管':running||view.busy?'暂停并接管':'人工接管'}</button></div>
    <div className="browser-context-actions"><button disabled={locked||!threadId} aria-expanded={externalOpen} onClick={()=>setExternalOpen(v=>!v)}>连接现有浏览器</button>{view.external?<button disabled={locked} onClick={()=>void external('detach')}>断开外部浏览器</button>:null}</div>
    {externalOpen?<section className="browser-external-setup" aria-label="外部浏览器连接">{threadId?<BrowserExtensionConnection threadId={threadId} workspaceId={workspaceId} disabled={locked} onOperation={action=>operation('external',{action,input_id:crypto.randomUUID()})} onAttached={()=>{setExternalOpen(false);setManual(true);setFrame(undefined);painted.current=undefined}}/>:null}<form onSubmit={event=>{event.preventDefault();void external('list')}}><label>本机 CDP 地址<input aria-label="本机 CDP 地址" value={endpoint} onChange={event=>{setEndpoint(event.target.value);setExternalTabs([])}} disabled={locked}/></label><button disabled={locked||!endpoint}>查找标签</button></form><p>也可选择已启用远程调试的本机 Chromium 标签。只连接所选标签；断开不会关闭原浏览器。</p>{externalTabs.map(tab=><article key={tab.candidate_id}><strong>{tab.title||'网页'}</strong><p>{tab.url}</p><button disabled={locked} onClick={()=>void external('attach',tab.candidate_id)}>连接此标签</button></article>)}</section>:null}
    {error?<div className="browser-error" role="alert">{error}</div>:null}
    <div ref={screenRef} className={`browser-screen ${canAct?'browser-screen--interactive':''}`} tabIndex={canAct?0:-1} role="group" aria-label="浏览器画面" onClick={event=>{if(!canAct)return;const point=coordinates(event);if(point){event.currentTarget.focus();void input('click',point)}}} onKeyDown={event=>{
      if(!canAct || event.nativeEvent.isComposing || event.key==='Process' || event.key==='Dead')return
      const special=['Enter','Tab','Escape','Backspace','Delete','Home','End','ArrowUp','ArrowDown','ArrowLeft','ArrowRight']
      if(special.includes(event.key) || event.key.length===1){event.preventDefault();if(event.key.length===1&&!event.ctrlKey&&!event.metaKey&&!event.altKey)void input('text',{text:event.key});else void input('key',{key:`${event.ctrlKey||event.metaKey?'ControlOrMeta+':''}${event.altKey?'Alt+':''}${event.shiftKey?'Shift+':''}${event.key===' '?'Space':event.key}`})}
    }}>
      {visibleFrame?<img ref={imageRef} src={visibleFrame.src} alt="当前浏览器页面" draggable={false} onLoad={()=>confirmPaintedFrame(visibleFrame)}/>:<div className="browser-placeholder">{view.open?<><LoaderCircle size={22}/><span>正在获取页面画面…</span></>:<><Globe size={28}/><span>{threadId?'让助手打开网页，或接管后输入地址。':'发送任务后，可在这里查看浏览器。'}</span></>}</div>}
    </div>
    <form className="browser-text-input" onSubmit={event=>{event.preventDefault();if(text.trim())void input('text',{text}).then(ok=>{if(ok&&alive.current)setText('')})}}><input aria-label="向浏览器输入文字" placeholder="点击页面输入框后，在此发送文字" disabled={!canAct} value={text} onChange={event=>setText(event.target.value)}/><button disabled={!canAct || !text}>输入</button><button type="button" disabled={!canAct} onClick={()=>void input('key',{key:'Enter'})}>Enter</button></form>
    <div className="browser-context-actions"><button disabled={!hasPaintedFrame||locked||!supportsImages} title={supportsImages?'冻结当前显示帧并作为真实图片附件加入聊天':'请先在模型设置中启用支持图片的模型'} onClick={()=>void capture()}>截图交给助手</button><button disabled={!hasPaintedFrame||locked} onClick={()=>void referenceSelection()}>引用页面选区</button><button disabled={!canAct||!view.uploads?.length} title={view.uploads?.length?'选择当前项目内的文件':'当前页面没有文件上传框'} onClick={()=>setUploadOpen(true)}>上传项目文件</button><button disabled={busy} aria-expanded={downloadsOpen} onClick={()=>setDownloadsOpen(v=>!v)}>下载（{view.downloads?.length||0}）</button></div>
    {downloadsOpen?<section aria-label="浏览器下载">{view.external?<p>外部浏览器的下载由原浏览器管理。</p>:null}{view.downloads?.length?view.downloads.map(item=><div key={item.id}><span>{item.name} · {item.status==='ready'?`${item.size} 字节`:item.status==='receiving'?'正在接收':item.error||'下载失败'}</span><button disabled={busy||item.status!=='ready'} onClick={()=>void download(item,'read')}>保存到本机</button><button disabled={busy||item.status==='receiving'} onClick={()=>void download(item,'delete')}>删除下载</button></div>):<p>暂无下载。单文件最多10 MB。</p>}<button disabled={locked||!!view.external} onClick={()=>void clearProfile()}>清除此聊天浏览器数据</button></section>:null}
    {uploadOpen&&threadId?<ProjectUploadPicker projectId={workspaceId} threadId={threadId} inputs={view.uploads||[]} uploadError={error} busy={busy} onUpload={(input_index,paths)=>input('upload',{input_index,paths})} onClose={()=>setUploadOpen(false)}/>:null}
    {threadId?<ImageSearchPanel threadId={threadId} workspaceId={workspaceId} disabled={locked} supportsImages={supportsImages} onReference={onReference}/>:null}
    <footer><span>{view.external?'仅所选外部标签 · ':view.profile_persistent?'此聊天保留登录状态 · ':''}画面预览不传输声音</span><button disabled={!canAct || !view.open} onClick={()=>void input('close')}>{view.external?'断开标签':(view.tabs?.length||0)>1?'关闭全部标签':'关闭页面'}</button></footer>
  </aside>
}
