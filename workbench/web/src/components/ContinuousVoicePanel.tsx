import {useEffect,useLayoutEffect,useRef,useState,type CSSProperties,type MouseEvent} from 'react'
import {createPortal} from 'react-dom'
import {AudioLines,LoaderCircle,Mic,MicOff,PhoneOff,Settings2,Volume2,VolumeX,X} from 'lucide-react'
import {devApi} from '../lib/developer'
import {mediaConfiguration} from './MediaSettings'
import {SegmentedVoiceSession,type VoiceState,type VoiceTurn,type VoiceScope,type VoiceRecovery} from '../lib/voice-session'
import {browserVoiceEnvironment} from '../lib/voice-browser'
import {RealtimeVoiceSession,browserRealtimeEnvironment} from '../lib/voice-realtime'
import {voiceHub,idleVoiceState} from '../lib/voice-hub'
import {acquireVoiceLease,releaseVoiceLease,useVoiceLease,requestVoiceStop,resolveVoiceLease,moveVoiceLease,persistVoiceRecovery,readVoiceRecovery,ownsVoiceLease} from '../lib/voice-lease'
import {voiceTaskApi} from '../lib/voice-tasks'
import '../voice.css'

type Props={permission?:'read-only'|'workspace-write'|'full-access';projectId:string;threadId:string|null;disabled:boolean;running:boolean;supportsImages:boolean;onTurn:(request:VoiceTurn)=>Promise<{runId:string}>;onCancelTurn:(scope:VoiceScope,id:string)=>Promise<void>;onRecovery:(value:VoiceRecovery)=>Promise<void>;recovery?:VoiceRecovery;onReference:(text:string)=>void;onOpenScreen:()=>void;onActiveChange:(active:boolean)=>void;onOpenThread?:(id:string)=>void;onEnsureThread?:()=>Promise<string>;statusTarget?:HTMLElement|null;onRevealControls?:()=>void;onConfigure?:()=>void;microphoneBusy?:boolean}
const labels:Record<VoiceState['phase'],string>={idle:'语音会话已结束',permission:'正在连接语音…',listening:'正在聆听',transcribing:'正在理解…',waiting:'正在处理你的请求…',synthesizing:'准备回答…',playing:'正在回答',reconnecting:'正在恢复连接…',interrupted:'回答已暂停',unknown:'语音已暂停',failed:'无法开始语音会话'}
function userMessage(error:unknown){
 const message=String(error).replace(/^(?:Error|DOMException):\s*/,'')
 if(/另一个窗口|原语音窗口/.test(message))return '另一个窗口正在使用麦克风，请先结束原语音。'
 if(/其他语音输入|此窗口仍有语音|麦克风正在/.test(message))return '麦克风正在用于其他语音输入，请先结束后再开始会话。'
 if(/NotAllowed|Permission|权限|denied/i.test(message))return '无法使用麦克风，请检查麦克风权限后重试。'
 if(/核对|未知|未确认|重发/.test(message))return '语音已暂停。请先核对原聊天的结果，再开始新的会话。'
 return '暂时无法连接语音服务，请检查设置后重试。'
}
export function ContinuousVoicePanel(props:Props){
 const {projectId,threadId}=props
 const [state,setState]=useState<VoiceState>(voiceHub.session?.state||idleVoiceState),[starting,setStarting]=useState(false),[error,setError]=useState(''),[setupRequired,setSetupRequired]=useState(false),[ack,setAck]=useState(false),[leaseNote,setLeaseNote]=useState(''),[leaseReviewed,setLeaseReviewed]=useState(false),[savedRecovery,setSavedRecovery]=useState<VoiceRecovery>()
 const hostLease=useVoiceLease(),[expanded,setExpanded]=useState(false),[popoverStyle,setPopoverStyle]=useState<CSSProperties>({}),popover=useRef<HTMLDivElement>(null)
 const latest=useRef(props),alive=useRef(true),generation=useRef(0),details=useRef<HTMLDetailsElement>(null),startRef=useRef<()=>Promise<void>>(async()=>{}),pendingStart=useRef(false)
 latest.current=props
 const current=voiceHub.session,review=current instanceof RealtimeVoiceSession?current.tasks?.review:undefined,owns=current?.scope.projectId===projectId&&current?.scope.threadId===threadId
 const controls=current instanceof SegmentedVoiceSession||current instanceof RealtimeVoiceSession?current:undefined
 const phaseLabel=setupRequired?'需要设置语音服务':state.active&&state.phase==='listening'&&state.microphoneMuted?'麦克风已静音':labels[state.phase]
 const visibleError=error||(!state.active&&state.phase==='failed'?userMessage(state.message):'')
 const close=()=>{if(details.current)details.current.open=false}
 const reveal=()=>{props.onRevealControls?.();if(details.current)details.current.open=true}
 const configure=()=>{close();setError('');setSetupRequired(false);props.onConfigure?.()}
 useEffect(()=>{let live=true;setSavedRecovery(undefined);if(threadId)void readVoiceRecovery({projectId,threadId}).then(value=>{if(live)setSavedRecovery(value)}).catch(()=>{});return()=>{live=false}},[projectId,threadId,state.phase])
 useLayoutEffect(()=>{
  const element=popover.current
  if(!expanded||!element)return
  // A closed native popover has no layout box. Show it before measuring so
  // reopening beside the inline controls cannot place a zero-width box offscreen.
  element.showPopover()
  const place=()=>{const summary=details.current?.querySelector('summary')?.getBoundingClientRect(),anchor=summary?.width?summary:details.current?.closest('section')?.getBoundingClientRect(),box=element.getBoundingClientRect();if(!anchor)return;const maxHeight=Math.max(1,Math.min(600,innerHeight-24)),width=box.width||Math.min(360,innerWidth-24),height=Math.min(box.height||element.scrollHeight||maxHeight,maxHeight);setPopoverStyle({left:Math.max(12,Math.min(anchor.right-width,innerWidth-width-12)),top:Math.max(12,Math.min(anchor.top-height-8,innerHeight-height-12)),right:'auto',bottom:'auto',maxHeight})}
  place();const observer=new ResizeObserver(place);observer.observe(element);window.addEventListener('resize',place);window.addEventListener('scroll',place,true)
  return()=>{observer.disconnect();window.removeEventListener('resize',place);window.removeEventListener('scroll',place,true);element.hidePopover()}
 },[expanded])
 useEffect(()=>{
  if(!expanded)return
  window.dispatchEvent(new CustomEvent('nexus:surface-opened',{detail:'voice-controls'}))
  const outside=(event:PointerEvent)=>{if(!details.current?.contains(event.target as Node))close()},other=(event:Event)=>{if((event as CustomEvent).detail!=='voice-controls')close()}
  document.addEventListener('pointerdown',outside);window.addEventListener('nexus:surface-opened',other)
  return()=>{document.removeEventListener('pointerdown',outside);window.removeEventListener('nexus:surface-opened',other)}
 },[expanded])
 useEffect(()=>{if(review?.status==='review'&&details.current)details.current.open=true},[review?.id,review?.status])
 useEffect(()=>{
  alive.current=true
  const refresh=()=>{setState(voiceHub.session?.state||idleVoiceState);const session=voiceHub.session;latest.current.onActiveChange(Boolean(session?.state.active&&session.scope.projectId===latest.current.projectId&&session.scope.threadId===latest.current.threadId))}
  refresh();const remove=voiceHub.subscribe(refresh)
  return()=>{alive.current=false;generation.current++;remove()}
 },[projectId,threadId])
 useEffect(()=>{if(props.disabled&&owns&&voiceHub.session?.state.active)void voiceHub.stop()},[props.disabled,owns])
 useEffect(()=>{
  const begin=()=>{if(details.current)details.current.open=true;pendingStart.current=true;if(!latest.current.disabled&&!latest.current.running&&!latest.current.microphoneBusy){pendingStart.current=false;void startRef.current()}}
  window.addEventListener('nexus:start-voice',begin);return()=>window.removeEventListener('nexus:start-voice',begin)
 },[])
 useEffect(()=>{if(pendingStart.current&&!props.disabled&&!props.running&&!props.microphoneBusy&&!starting){pendingStart.current=false;void startRef.current()}},[props.disabled,props.running,props.microphoneBusy,starting,threadId])
 async function start(switchTarget=false){
  if(voiceHub.session?.state.active&&!switchTarget)return
  if(props.disabled||props.running||starting||props.microphoneBusy)return
  if(!threadId){if(props.onEnsureThread)await props.onEnsureThread();else setError('请先打开一个聊天，再开始语音会话。');return}
  setStarting(true);setError('');setSetupRequired(false)
  const epoch=++generation.current
  try{
   if(state.phase==='unknown'&&!ack)throw Error('请先核对原聊天和媒体回执，不会重发旧录音')
   // A dictation capture in this renderer owns the same host lease. Never
   // release that capture just because this independent voice action started.
   if(ownsVoiceLease()&&!voiceHub.session?.state.active){if(voiceHub.session)await voiceHub.stop();if(ownsVoiceLease())throw Error('其他语音输入正在使用麦克风')}
   if(voiceHub.session?.state.active)await voiceHub.stop()
   if(voiceHub.session?.state.phase==='unknown'&&!ack)throw Error('原聊天停止结果未知，请先核对')
   if(ownsVoiceLease())throw Error('麦克风正在用于其他语音输入，请先结束')
   if(ack)voiceHub.clearAcknowledged()
   const scope={projectId,threadId},config=await mediaConfiguration()
   if(!alive.current||generation.current!==epoch)return
   const realtimeEnabled=config.realtime_enabled===true
   if(!realtimeEnabled&&(!config.transcription_enabled||!config.speech_enabled)){setSetupRequired(true);setError('先设置语音服务，即可开始对话。');return}
   const view=await devApi(scope,'media')
   if(!alive.current||generation.current!==epoch)return
   if(!view.root||typeof view.project_fingerprint!=='string'||!/^[a-f0-9]{64}$/.test(view.project_fingerprint))throw Error('聊天工作目录或项目授权回执不可用')
   const selected:VoiceScope={projectId,threadId,root:view.root,projectFingerprint:view.project_fingerprint},owner=latest.current
   const env=browserVoiceEnvironment(request=>owner.onTurn(request),(scope,id)=>owner.onCancelTurn(scope,id),value=>persistVoiceRecovery(value))
   const realtime=browserRealtimeEnvironment({...env,persist:persistVoiceRecovery})
   realtime.taskControl={api:voiceTaskApi,move:moveVoiceLease,persist:(review,result)=>persistVoiceRecovery({text:review.prompt||'切换语音目标 '+review.target.threadId,requestId:review.id,status:result?'task-'+String(result.status):review.status==='unknown'?'unknown':'task-submitting',at:Date.now(),runId:typeof result?.run_id==='string'?result.run_id:undefined,task:{action:review.action,target:review.target,projectName:review.projectName,permission:review.permission,result}}),permission:async()=>owner.permission==='read-only'||!owner.permission?'read-only':'workspace-write'}
   const next=realtimeEnabled?new RealtimeVoiceSession(selected,realtime,()=>voiceHub.changed()):new SegmentedVoiceSession(selected,env,()=>voiceHub.changed())
   const acquired=await acquireVoiceLease(selected,()=>voiceHub.stop())
   if(!alive.current||generation.current!==epoch){await releaseVoiceLease('voice',acquired.generation);return}
   voiceHub.attach(next);setAck(false);await next.start()
  }catch(error){if(alive.current&&generation.current===epoch)setError(userMessage(error))}
  finally{if(alive.current&&generation.current===epoch)setStarting(false)}
 }
 startRef.current=start
 function activate(event:MouseEvent<HTMLElement>){
  event.preventDefault()
  if(state.active||starting||visibleError||state.phase==='unknown'){if(details.current)details.current.open=!details.current.open;return}
  if(props.disabled||props.running||props.microphoneBusy)return
  if(details.current)details.current.open=true
  void start()
 }
 function stop(){generation.current++;pendingStart.current=false;setStarting(false);if(voiceHub.session?.state.active)void voiceHub.stop()}
 const triggerLabel=state.active||starting?'语音会话控制':'开始语音会话'
 const actions=<div className="voice-session-actions" role="group" aria-label="语音会话控制">
  <button type="button" className="voice-session-action" aria-label={state.microphoneMuted?'取消麦克风静音':'静音麦克风'} title={state.microphoneMuted?'取消麦克风静音':'静音麦克风'} aria-pressed={Boolean(state.microphoneMuted)} disabled={!state.active||state.phase==='permission'} onClick={()=>controls?.toggleMicrophoneMute()}>{state.microphoneMuted?<MicOff size={18}/>:<Mic size={18}/>}</button>
  <button type="button" className="voice-session-action" aria-label={state.speakerMuted?'取消扬声器静音':'静音扬声器'} title={state.speakerMuted?'取消扬声器静音':'静音扬声器'} aria-pressed={Boolean(state.speakerMuted)} disabled={!state.active||state.phase==='permission'} onClick={()=>controls?.toggleSpeakerMute()}>{state.speakerMuted?<VolumeX size={18}/>:<Volume2 size={18}/>}</button>
  <button type="button" className="voice-session-action voice-session-end" aria-label="停止语音会话" title={starting?'取消连接':'结束语音会话'} onClick={stop}><PhoneOff size={18}/></button>
 </div>
 return <section className={`continuous-voice voice-session-control ${state.active||starting?'voice-session-control--active':''}`} aria-label="持续语音会话">{state.active||starting?actions:null}<details ref={details} onToggle={event=>{if(event.target===event.currentTarget)setExpanded(event.currentTarget.open)}} onKeyDown={event=>{if(event.key==='Escape'){event.preventDefault();event.stopPropagation();close();if(state.active||starting)details.current?.closest('section')?.querySelector<HTMLButtonElement>('.voice-session-actions button')?.focus();else details.current?.querySelector('summary')?.focus()}}}>
  <summary className="voice-session-trigger" aria-label={triggerLabel} title={triggerLabel} aria-disabled={!state.active&&!starting&&(props.disabled||props.running||props.microphoneBusy)||undefined} onClick={activate}><AudioLines size={18}/><span>语音会话</span></summary>
  <div ref={popover} popover="manual" className="voice-popover voice-session-card" style={popoverStyle}>
   <header className="voice-session-heading"><AudioLines size={18}/><h3>语音会话</h3><button type="button" className="voice-session-close" aria-label="关闭语音控制" onClick={close}><X size={16}/></button></header>
   <p className="voice-session-status" role="status" aria-live="polite">{(starting||state.phase==='permission')?<LoaderCircle size={16} className="voice-session-spinner"/>:null}{starting&&!state.active?'正在连接语音…':phaseLabel}{state.active&&!owns?' · 另一聊天':''}</p>
   {visibleError?<div className="voice-session-notice" role="alert"><p>{visibleError}</p><div>{setupRequired?null:<button type="button" disabled={props.disabled||props.running||props.microphoneBusy||starting||state.phase==='unknown'&&!ack} onClick={()=>void start()}>重试连接</button>}{props.onConfigure?<button type="button" onClick={configure}><Settings2 size={14}/>设置语音</button>:null}</div></div>:null}
   {!state.active&&!starting&&!visibleError?<button type="button" className="voice-session-start" disabled={props.disabled||props.running||props.microphoneBusy||state.phase==='unknown'&&!ack} onClick={()=>void start()}>开始对话</button>:null}
   <details className="voice-session-details" open={state.phase==='unknown'||review?.status==='review'||undefined}><summary>更多语音选项</summary>
    {state.phase==='unknown'?<><p>请先查看原聊天，核对尚未确认的操作。</p><label><input type="checkbox" checked={ack} onChange={event=>setAck(event.target.checked)}/>已核对原聊天和媒体回执，仅开始新录音</label></>:null}
    {hostLease&&!state.active?<div aria-label="主机语音所有权"><p>麦克风正在用于{hostLease.thread_id?'另一语音会话':'语音输入'}{hostLease.title?`：${hostLease.title}`:''}。请先结束原输入；过期状态不代表设备已关闭。</p><button type="button" onClick={()=>void requestVoiceStop(hostLease).catch(error=>setError(userMessage(error)))}>请求原窗口停止语音</button>{hostLease.thread_id?<button type="button" onClick={()=>props.onOpenThread?.(hostLease.thread_id)}>查看原语音聊天</button>:null}{['expired','unknown'].includes(hostLease.status)?<><label>旧窗口核对说明<input aria-label="旧语音窗口核对说明" value={leaseNote} onChange={event=>setLeaseNote(event.target.value)}/></label><label><input type="checkbox" checked={leaseReviewed} onChange={event=>setLeaseReviewed(event.target.checked)}/>已确认旧窗口语音和麦克风已停止</label><button type="button" disabled={!leaseReviewed||leaseNote.trim().length<12} onClick={()=>void resolveVoiceLease(hostLease,leaseNote).then(()=>{setLeaseNote('');setLeaseReviewed(false)}).catch(error=>setError(userMessage(error)))}>记录核对并释放过期所有权</button></>:null}</div>:null}
    {current&&!owns?<p>语音绑定聊天：{current.scope.threadId}<button type="button" onClick={()=>props.onOpenThread?props.onOpenThread(current.scope.threadId):window.dispatchEvent(new CustomEvent('nexus:voice-open-thread',{detail:current.scope.threadId}))}>返回语音聊天</button>{state.active?<button type="button" disabled={!threadId||props.disabled||props.running||starting||props.microphoneBusy} onClick={()=>void start(true)}>停止原语音并切换到当前聊天</button>:null}</p>:null}
    {state.active?<div className="voice-session-extra-actions"><button type="button" disabled={state.microphoneMuted} onClick={()=>voiceHub.session?.commit()}>发送当前一句</button><button type="button" onClick={()=>void voiceHub.session?.interrupt()}>打断并继续说</button>{state.playbackPending?<button type="button" onClick={()=>void voiceHub.session?.resumePlayback()}>继续播放回答</button>:null}<button type="button" disabled={!owns||!props.supportsImages} onClick={props.onOpenScreen}>选择已授权应用画面</button></div>:null}
    {review?<aside aria-label="语音任务审阅"><strong>{review.action==='create_task'?'创建并启动新聊天':review.action==='followup_task'?'向指定聊天发送跟进':'切换语音目标'} · {review.title}</strong><p>目标项目：{review.projectName}（{review.target.projectId}） · 聊天：{review.target.threadId} · {review.target.root} · 权限上限：{review.permission}</p>{review.prompt?<pre>{review.prompt}</pre>:null}<p>操作状态：{review.status}。仅在本机确认后执行，工具仍遵守目标聊天审批。</p>{review.message?<p role="alert">{review.message}</p>:null}{review.status==='review'?<><button type="button" onClick={()=>{if(current instanceof RealtimeVoiceSession)current.tasks?.approve(review.id,true)}}>确认此目标并执行</button><button type="button" onClick={()=>{if(current instanceof RealtimeVoiceSession)current.tasks?.approve(review.id,false)}}>拒绝此语音操作</button></>:null}<button type="button" onClick={()=>props.onOpenThread?.(review.target.threadId)}>查看目标聊天</button></aside>:null}
    {savedRecovery&&savedRecovery.status!=='completed'?<p>已保存绑定聊天的语音记录，不会自动重发：{savedRecovery.text}{savedRecovery.task?` · 目标项目 ${savedRecovery.task.projectName||savedRecovery.task.target.projectId}（${savedRecovery.task.target.projectId}）/聊天 ${savedRecovery.task.target.threadId} · 请求 ${savedRecovery.requestId} · ${savedRecovery.status}`:''}{savedRecovery.task?<button type="button" onClick={()=>props.onOpenThread?.(savedRecovery.task!.target.threadId)}>查看记录的目标聊天</button>:null}<button type="button" disabled={props.disabled||state.active&&owns} onClick={()=>props.onReference(savedRecovery.text)}>保存的语音转写加入输入框（不发送）</button></p>:null}
    {state.screen?<p>下一轮画面：{state.screen.source.app_id} · {state.screen.source.revision}<button type="button" onClick={()=>voiceHub.session?.removeScreen()}>移除语音画面</button></p>:null}
    {state.text?<div className="voice-session-transcript"><strong>本轮转写</strong><p>{state.text}</p></div>:null}
    {props.recovery&&props.recovery.status!=='completed'?<p>已保存未确认的语音转写，不会自动重发：{props.recovery.text}<button type="button" disabled={props.disabled||state.active&&owns} onClick={()=>props.onReference(props.recovery!.text)}>转写加入输入框</button></p>:null}
    {state.message?<p className="voice-session-diagnostic">{state.message.replace(/^Error:\s*/,'')}</p>:null}
   </details>
  </div>
 </details>{props.statusTarget&&(state.active||state.phase==='unknown')?createPortal(<div className="voice-active-indicator" role="status"><AudioLines size={14}/><span>{phaseLabel}{!owns&&current?' · 另一聊天':''}</span><button type="button" onClick={reveal}>语音控制</button>{state.active?<button type="button" aria-label="停止当前语音" onClick={()=>void voiceHub.stop()}>停止</button>:null}</div>,props.statusTarget):null}</section>
}
