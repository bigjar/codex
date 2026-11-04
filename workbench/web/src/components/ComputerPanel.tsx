import {useEffect, useLayoutEffect, useRef, useState} from 'react'
import {currentVoiceScope,VOICE_ACTIVE_EVENT,VOICE_SCREEN_EVENT} from '../lib/voice-session'
import './ComputerPanel.css'

type Snapshot={app_id:string;window_id:number;revision:string;observed_at?:string;ax_text?:string;point_width?:number;point_height?:number;windows?:{window_id:number;title:string}[];screenshot?:{data:string;mime_type:string;width:number;height:number}}
type Panel={available:boolean;busy?:boolean;uncertain?:boolean;can_acknowledge?:boolean;permissions?:{accessibility?:boolean;screen_capture?:boolean;pid?:number;helper_bundle_path?:string};apps?:{app_id:string;name:string;frontmost?:boolean}[];allowed_apps?:string[];session_apps?:string[];always_apps?:{app_id:string;name:string}[];snapshot?:Snapshot}

export function ComputerPanel({threadId,workspaceId,running,onClose,onReference}:{threadId:string|null;workspaceId:string;running:boolean;onClose:()=>void;onReference:(text:string,attachments?:{id:string}[])=>void}) {
  const [state,setState]=useState<Panel>({available:false}),[error,setError]=useState(''),[pending,setPending]=useState(false),[selected,setSelected]=useState(''),[selectedWindow,setSelectedWindow]=useState('')
  const [voiceScope,setVoiceScope]=useState(currentVoiceScope),[shown,setShown]=useState(''),[clock,setClock]=useState(Date.now()),[voiceNotice,setVoiceNotice]=useState('')
  const image=useRef<HTMLImageElement>(null)
  const snapshot=state.snapshot?.app_id===selected?state.snapshot:undefined
  const alwaysAllowed=state.always_apps?.some(app=>app.app_id===selected)
  const sessionAllowed=state.session_apps?.includes(selected)
  const locked=running||state.busy||pending
  const automaticAttempts=useRef(new Set<string>())
  const missing=state.permissions?.accessibility===false?'accessibility':state.permissions?.screen_capture===false?'screen_capture':null
  const voiceActive=voiceScope?.projectId===workspaceId&&voiceScope.threadId===threadId
  const imageUrl=snapshot?.screenshot?`data:${snapshot.screenshot.mime_type};base64,${snapshot.screenshot.data}`:undefined
  const screenFresh=Boolean(snapshot?.observed_at&&Date.parse(snapshot.observed_at)<=clock&&clock-Date.parse(snapshot.observed_at)<=30000)
  useEffect(()=>{const listener=()=>setVoiceScope(currentVoiceScope());window.addEventListener(VOICE_ACTIVE_EVENT,listener);const timer=setInterval(()=>setClock(Date.now()),1000);return()=>{window.removeEventListener(VOICE_ACTIVE_EVENT,listener);clearInterval(timer)}},[])
  useLayoutEffect(()=>{if(imageUrl&&image.current?.complete&&image.current.naturalWidth&&image.current.currentSrc===imageUrl)setShown(snapshot!.revision);else setShown('')},[imageUrl,snapshot?.revision])
  useEffect(()=>{
    if(!threadId)return
    let alive=true,controller:AbortController|undefined,timer:number|undefined
    const poll=async()=>{
      controller=new AbortController()
      try{const r=await fetch(`/api/computer/${encodeURIComponent(threadId)}?${new URLSearchParams({workspace_id:workspaceId})}`,{signal:controller.signal,cache:'no-store'}),v=await r.json();if(!r.ok||v.ok===false)throw Error(v.detail||v.error);if(alive){setState(v.result);setError('')}}catch(e){if(alive&&!controller.signal.aborted)setError(e instanceof Error?e.message:'桌面服务不可用')}finally{if(alive)timer=window.setTimeout(poll,1500)}
    }
    void poll();return()=>{alive=false;controller?.abort();clearTimeout(timer)}
  },[threadId,workspaceId])
  useEffect(()=>{
    if(!threadId||!state.available||locked||!missing)return
    const key=`${state.permissions?.pid??'helper'}:${missing}`
    if(automaticAttempts.current.has(key))return
    automaticAttempts.current.add(key)
    void action('permissions',{automatic:true})
  },[threadId,workspaceId,state.available,state.permissions?.pid,missing,locked])
  async function action(operation:string,extra:Record<string,unknown>={}) {
    if(!threadId||locked)return
    setPending(true);setError('')
    try{const response=await fetch(`/api/computer/${encodeURIComponent(threadId)}/${operation}`,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({workspace_id:workspaceId,...extra})}),value=await response.json();if(!response.ok||value.ok===false)throw Error(value.detail||value.error||'桌面操作失败');if(operation==='snapshot')setState(s=>({...s,snapshot:value.result}));const r=await fetch(`/api/computer/${encodeURIComponent(threadId)}?${new URLSearchParams({workspace_id:workspaceId})}`,{cache:'no-store'}),v=await r.json();if(!r.ok||v.ok===false)throw Error(v.detail||v.error);setState(v.result)}catch(e){setError(e instanceof Error?e.message:'桌面操作失败')}finally{setPending(false)}
  }
  async function reference(){if(!threadId||!snapshot?.screenshot)return;setPending(true);setError('');try{const r=await fetch(`/api/computer/${encodeURIComponent(threadId)}/reference`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({workspace_id:workspaceId,app_id:snapshot.app_id,window_id:snapshot.window_id,revision:snapshot.revision})}),v=await r.json();if(!r.ok)throw Error(v.detail||'无法引用画面');onReference(v.context||`请参考已冻结的桌面截图：应用 ${snapshot.app_id}，窗口 ${snapshot.window_id}，版本 ${snapshot.revision}。此图片是历史快照；操作前重新核对当前现场。`,(v.attachments||[v.attachment]).map((item:{id:string})=>({id:item.id})))}catch(e){setError(String(e))}finally{setPending(false)}}
  async function voiceReference(){if(!threadId||!snapshot||shown!==snapshot.revision||!voiceActive||!screenFresh)return;setPending(true);setError('');try{const r=await fetch(`/api/computer/${encodeURIComponent(threadId)}/reference`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({workspace_id:workspaceId,app_id:snapshot.app_id,window_id:snapshot.window_id,revision:snapshot.revision,for_voice:true})}),v=await r.json();if(!r.ok||v.ok===false)throw Error(v.detail||'无法引用语音画面');if(!v.source?.observed_at||!v.source?.expires_at)throw Error('语音画面缺少可信短时效绑定');window.dispatchEvent(new CustomEvent(VOICE_SCREEN_EVENT,{detail:{projectId:workspaceId,threadId,attachment:{id:v.attachment.id},attachments:(v.attachments||[v.attachment]).map((item:{id:string})=>({id:item.id})),context:v.context,source:v.source}}));setVoiceNotice('已加入当前聊天的下一语音轮；不自动刷新或抓取其他应用。')}catch(error){setError(String(error))}finally{setPending(false)}}
  return <aside className="computer-panel" aria-label="原生桌面面板">
    <header><strong>原生桌面</strong><button aria-label="关闭桌面面板" onClick={onClose}>×</button></header>
    {!threadId?<p>先建立聊天，再为该聊天允许访问应用。</p>:!state.available?<p>当前设备的原生桌面服务不可用。此功能需要 macOS 14 或更新版本及已构建的桌面服务。</p>:<>
      <p>选择允许当前聊天或始终允许。获准应用的普通操作无需重复确认；所有聊天共用本机桌面。</p>
      <div className="computer-permissions">辅助功能：{state.permissions?.accessibility?'已授权':'未授权'} · 屏幕录制：{state.permissions?.screen_capture?'已授权':'未授权'}</div>
      {missing?<div className="computer-warning" role="status"><p>首次使用会自动打开缺失的 macOS 授权页：先开启辅助功能，再开启录屏与系统录音。请分别检查 NEXUS Workbench 和 NEXUS Computer Use；完成后返回此处，系统要求时重启工作台。</p>{state.permissions?.helper_bundle_path?<details><summary>Computer Use 应用位置</summary><code>{state.permissions.helper_bundle_path}</code></details>:null}</div>:null}
      <button disabled={locked} onClick={()=>void action('permissions')}>申请 macOS 权限</button>
      <label>允许访问的应用<select aria-label="桌面应用" value={selected} disabled={locked} onChange={e=>{setSelected(e.target.value);setSelectedWindow('')}}><option value="">选择正在运行的应用</option>{state.apps?.map(app=><option key={app.app_id} value={app.app_id}>{app.name} · {app.app_id}</option>)}</select></label>
      <button disabled={locked||!state.apps?.some(app=>app.frontmost)} onClick={()=>{const app=state.apps?.find(app=>app.frontmost);if(app){setSelected(app.app_id);setSelectedWindow('')}}}>选择当前活动应用</button>
      <button disabled={locked||!selected||alwaysAllowed} onClick={()=>void action('allow',{app_id:selected,scope:'session',enabled:!sessionAllowed})}>{sessionAllowed?'撤销当前聊天授权':'允许当前聊天'}</button>
      <button disabled={locked||!selected||alwaysAllowed} onClick={()=>void action('allow',{app_id:selected,name:state.apps?.find(app=>app.app_id===selected)?.name||selected,scope:'always',enabled:true})}>{alwaysAllowed?'已始终允许':'始终允许'}</button>
      <p>当前聊天已允许：{state.session_apps?.join('、')||'无'}。临时授权在工作台退出后失效。</p>
      <section aria-label="始终允许的应用"><strong>始终允许的应用</strong><p>适用于此工作台的所有聊天，重启后仍有效。可随时撤销。</p>{state.always_apps?.length?state.always_apps.map(app=><div key={app.app_id}><span>{app.name||app.app_id}</span><button disabled={locked} aria-label={`撤销始终允许 ${app.name||app.app_id}`} onClick={()=>void action('allow',{app_id:app.app_id,scope:'always',enabled:false})}>撤销</button></div>):<p>尚无始终允许的应用</p>}</section>
      {snapshot?.windows?.length?<label>应用窗口<select aria-label="桌面窗口" disabled={locked} value={selectedWindow} onChange={e=>setSelectedWindow(e.target.value)}><option value="">当前活动窗口</option>{snapshot.windows.map(window=><option key={window.window_id} value={window.window_id}>{window.title||`窗口 ${window.window_id}`}</option>)}</select></label>:null}
      <button disabled={locked||!selected||!state.allowed_apps?.includes(selected)} onClick={()=>void action('snapshot',{app_id:selected,...(selectedWindow?{window_id:Number(selectedWindow)}:{})})}>刷新应用现场</button>
      <button disabled={pending||!snapshot?.screenshot||!selected||!state.allowed_apps?.includes(selected)} onClick={()=>void reference()}>引用到聊天</button>
      <button disabled={pending||!voiceActive||!screenFresh||shown!==snapshot?.revision||!snapshot?.screenshot||!selected||!state.allowed_apps?.includes(selected)} onClick={()=>void voiceReference()}>画面加入下一语音轮</button>
      {voiceActive?<p>语音仅使用您主动选择的已显示授权应用截图，30秒后失效；刷新画面仍需点击“刷新应用现场”。</p>:null}
      {voiceNotice?<p role="status">{voiceNotice}</p>:null}
      {state.busy?<p role="status">模型正在使用桌面，等待本轮结束后可修改授权或刷新。</p>:null}
      {state.uncertain?<div className="computer-warning"><p>上次操作结果未知。请先刷新获授权应用的现场，核对真实结果；确认后可解除桌面暂停。恢复旧运行仍须核对其未知调用证据。</p><button disabled={locked||!state.snapshot||!state.can_acknowledge} onClick={()=>void action('acknowledge')}>已核对现场，解除暂停</button></div>:null}
      {snapshot?.screenshot?<img ref={image} alt="获授权原生应用窗口截图" src={imageUrl} onLoad={()=>{if(image.current?.complete&&image.current.naturalWidth&&image.current.currentSrc===imageUrl)setShown(snapshot.revision)}}/>:null}
      {snapshot?<details><summary>窗口文本</summary><pre>{snapshot.ax_text||'当前窗口未提供辅助功能文本'}</pre></details>:null}
    </>}
    {error?<p className="computer-error" role="alert">{error}</p>:null}
  </aside>
}
