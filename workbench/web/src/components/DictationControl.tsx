import {useEffect,useRef,useState,type ReactNode} from 'react'
import {createPortal} from 'react-dom'
import {ArrowUp,Check,LoaderCircle,Mic,X} from 'lucide-react'
import {devApi,devBody,type DevScope} from '../lib/developer'
import {mediaConfiguration} from './MediaSettings'
import {registerDraftFlusher} from '../lib/drafts'
import {acquireVoiceLease,ownsVoiceLease,releaseVoiceLease} from '../lib/voice-lease'
import {cancelVoiceMedia} from '../lib/voice-browser'
import type {VoiceReceipt,VoiceScope} from '../lib/voice-session'

type Phase='idle'|'starting'|'recording'|'recorded'|'transcribing'|'committing'|'unavailable'|'failed'
type Props={scope:DevScope;disabled:boolean;suspended:boolean;target:HTMLElement|null;onBegin:()=>void;onTranscript:(text:string,send:boolean)=>Promise<void>;onBusyChange:(busy:boolean)=>void;onConfigure:()=>void;onRecords:()=>void}
type Operation={epoch:number;scope:VoiceScope;id:string;sent:boolean}
function encode(blob:Blob){return new Promise<string>((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(String(reader.result).split(',')[1]);reader.onerror=()=>reject(Error('无法读取录音'));reader.readAsDataURL(blob)})}

/** A single user-confirmed recording produces draft text, never a conversation turn. */
export function DictationControl(props:Props){
 const [phase,setPhase]=useState<Phase>('idle'),[message,setMessage]=useState(''),[seconds,setSeconds]=useState(0),[level,setLevel]=useState(0)
 const latest=useRef(props);latest.current=props
 const alive=useRef(false),epoch=useRef(0),phaseRef=useRef<Phase>('idle'),leaseOwned=useRef(false),stream=useRef<MediaStream|undefined>(undefined),recorder=useRef<MediaRecorder|undefined>(undefined),context=useRef<AudioContext|undefined>(undefined),timer=useRef<ReturnType<typeof setInterval>|undefined>(undefined),operation=useRef<Operation|undefined>(undefined),confirm=useRef(false),sendOnComplete=useRef(false),limitReached=useRef(false),buffered=useRef<{blob:Blob;duration:number;pending:Operation}|undefined>(undefined),started=useRef(0),trigger=useRef<HTMLButtonElement>(null)
 const update=(next:Phase,text='')=>{phaseRef.current=next;if(alive.current){setPhase(next);setMessage(text)}latest.current.onBusyChange(['starting','recording','recorded','transcribing','committing'].includes(next))}
 const valid=(token:number)=>alive.current&&epoch.current===token
 const freeMicrophone=()=>{clearInterval(timer.current);timer.current=undefined;stream.current?.getTracks().forEach(track=>track.stop());stream.current=undefined;void context.current?.close().catch(()=>{});context.current=undefined;if(leaseOwned.current){leaseOwned.current=false;void releaseVoiceLease('dictation')}}
 const cancel=()=>{const pending=operation.current;epoch.current++;confirm.current=false;buffered.current=undefined;operation.current=undefined;if(recorder.current?.state==='recording')recorder.current.stop();recorder.current=undefined;freeMicrophone();if(pending?.sent)void cancelVoiceMedia(pending.scope,pending.id).catch(()=>{});update('idle');trigger.current?.focus({preventScroll:true})}
 useEffect(()=>{alive.current=true;return()=>{alive.current=false;cancel()}},[])
 const key=JSON.stringify([props.scope.projectId,props.scope.threadId])
 useEffect(()=>{cancel();return registerDraftFlusher('dictation:'+key,async()=>{cancel()})},[key])
 useEffect(()=>{if(props.suspended||props.disabled)cancel()},[props.suspended,props.disabled])
 useEffect(()=>{const hidden=()=>{if(document.hidden)cancel()};document.addEventListener('visibilitychange',hidden);return()=>document.removeEventListener('visibilitychange',hidden)},[])
 useEffect(()=>{if(!['starting','recording','recorded','transcribing','committing'].includes(phase))return;const key=(event:KeyboardEvent)=>{if(event.key==='Escape'){event.preventDefault();event.stopPropagation();if(['recording','recorded'].includes(phaseRef.current))finish(false);else if(phaseRef.current!=='committing')cancel()}};document.addEventListener('keydown',key,true);return()=>document.removeEventListener('keydown',key,true)},[phase])

 async function transcribe(blob:Blob,duration:number,pending:Operation){
  freeMicrophone();if(!valid(pending.epoch))return
  update('transcribing')
  try{
   const data=await encode(blob);if(!valid(pending.epoch))return
   pending.sent=true
   const receipt=await devApi(pending.scope,'dictation',devBody(pending.scope,{root:pending.scope.root,expected_project_fingerprint:pending.scope.projectFingerprint,request_id:pending.id,confirmed:true,data,mime_type:blob.type.split(';')[0],duration_seconds:duration})) as VoiceReceipt
   if(!valid(pending.epoch))return
   const text=receipt.result?.text?.trim();if(receipt.status!=='completed'||!text)throw Error('没有获得完整的转写内容')
   operation.current=undefined;update('committing');try{await latest.current.onTranscript(text,sendOnComplete.current)}catch{if(valid(pending.epoch))update('failed','转写已保留在草稿中，但保存尚未确认，请检查草稿状态。');return}if(!valid(pending.epoch))return
   update('idle');trigger.current?.focus({preventScroll:true})
  }catch{if(valid(pending.epoch)){operation.current=undefined;update('failed','转写未完成。请查看语音记录后再试。')}}
 }
 async function start(){
  if(props.disabled||props.suspended||['starting','recording','recorded','transcribing','committing'].includes(phaseRef.current))return
  const token=++epoch.current;update('starting');confirm.current=false;sendOnComplete.current=false;limitReached.current=false;buffered.current=undefined;setSeconds(0);setLevel(0)
  try{
   if(ownsVoiceLease())throw Error('busy')
   const config=await mediaConfiguration();if(!valid(token))return
   if(!config.transcription_enabled){update('unavailable','语音输入尚未设置');return}
   const view=await devApi(props.scope,'media');if(!valid(token))return
   if(!view.root||typeof view.project_fingerprint!=='string'||!/^[a-f0-9]{64}$/.test(view.project_fingerprint))throw Error('scope')
   const scope:VoiceScope={projectId:props.scope.projectId,threadId:props.scope.threadId||'',root:view.root,projectFingerprint:view.project_fingerprint}
   await acquireVoiceLease(scope,async()=>cancel(),'dictation');leaseOwned.current=true
   if(!valid(token)){freeMicrophone();return}
   if(!navigator.mediaDevices?.getUserMedia||!globalThis.MediaRecorder)throw Error('unsupported')
   const selected=await navigator.mediaDevices.getUserMedia({audio:{echoCancellation:true,noiseSuppression:true,autoGainControl:true}})
   if(!valid(token)){selected.getTracks().forEach(track=>track.stop());return}
   stream.current=selected;const mime=['audio/webm;codecs=opus','audio/mp4','audio/ogg;codecs=opus'].find(value=>MediaRecorder.isTypeSupported(value)),next=new MediaRecorder(selected,mime?{mimeType:mime}:undefined),chunks:BlobPart[]=[];let bytes=0,failed=false
   const pending:Operation={epoch:token,scope,id:crypto.randomUUID(),sent:false};operation.current=pending;recorder.current=next
   const fail=()=>{if(!valid(token))return;failed=true;confirm.current=false;if(next.state==='recording')next.stop();freeMicrophone();update('failed','录音已中断，请重新开始。')}
   next.ondataavailable=event=>{chunks.push(event.data);bytes+=event.data.size;if(bytes>10_000_000)fail()}
   next.onerror=fail
   next.onstop=()=>{if(!valid(token))return;const duration=Math.min(60,Math.max(.01,(performance.now()-started.current)/1000));freeMicrophone();if(!valid(token)||failed)return;const blob=new Blob(chunks,{type:next.mimeType||'audio/webm'});if(!blob.size||blob.size>10_000_000){update('failed','没有录到有效声音，请重试。');return}if(confirm.current)void transcribe(blob,duration,pending);else if(limitReached.current){buffered.current={blob,duration,pending};update('recorded')}}
   selected.getTracks().forEach(track=>track.addEventListener('ended',()=>{if(next.state==='recording')fail()}))
   let analyser:AnalyserNode|undefined,samples:Float32Array<ArrayBuffer>|undefined,metering:AudioContext|undefined
   try{const audio=new AudioContext();metering=audio;context.current=audio;await audio.resume();if(!valid(token)){selected.getTracks().forEach(track=>track.stop());void audio.close().catch(()=>{});return}const source=audio.createMediaStreamSource(selected);analyser=audio.createAnalyser();analyser.fftSize=256;samples=new Float32Array(analyser.fftSize);source.connect(analyser)}catch{void metering?.close().catch(()=>{});if(context.current===metering)context.current=undefined; /* Meter is optional. */ }
   if(!valid(token)){selected.getTracks().forEach(track=>track.stop());return}
   props.onBegin();started.current=performance.now();next.start(250);update('recording')
   timer.current=setInterval(()=>{if(!valid(token))return;const elapsed=(performance.now()-started.current)/1000;setSeconds(Math.floor(elapsed));if(analyser&&samples){analyser.getFloatTimeDomainData(samples);let sum=0;for(const value of samples)sum+=value*value;setLevel(Math.min(1,Math.sqrt(sum/samples.length)*8))}if(elapsed>=60&&next.state==='recording'){limitReached.current=true;next.stop()}},100)
  }catch(error){if(!valid(token))return;freeMicrophone();const type=error instanceof DOMException?error.name:'';update('failed',type==='NotAllowedError'?'麦克风访问被拒绝，请在系统权限中允许后重试。':type==='NotFoundError'?'未找到可用麦克风。':error instanceof Error&&error.message==='busy'?'麦克风正在被语音会话使用，请先结束会话。':'暂时无法开始语音输入，请重试。')}
 }
 function finish(send:boolean){sendOnComplete.current=send;if(buffered.current){const audio=buffered.current;buffered.current=undefined;void transcribe(audio.blob,audio.duration,audio.pending);return}if(recorder.current?.state==='recording'){confirm.current=true;recorder.current.stop()}}
 const busy=['starting','recording','recorded','transcribing','committing'].includes(phase)
 let status:ReactNode=null
 if(busy)status=<div className="dictation-recording" role="group" aria-label="语音输入" onKeyDown={event=>{if(event.key==='Escape'){event.preventDefault();cancel()}}}><button type="button" className="dictation-icon" aria-label={phase==='transcribing'?'取消转写':'取消语音输入'} title="取消" disabled={phase==='committing'} onClick={cancel}><X size={18}/></button><div className="dictation-wave" aria-hidden="true">{phase==='recording'||phase==='recorded'?Array.from({length:33},(_,index)=><i key={index} style={{height:4+Math.max(.08,level)*20*(.35+Math.sin(index*1.7)**2)}}/>):<LoaderCircle size={18} className="dictation-spinner"/>}</div><span className="dictation-label" role="status">{phase==='starting'?'正在准备麦克风…':phase==='transcribing'?'正在转写…':phase==='committing'?'正在保存草稿…':phase==='recorded'?'录音已结束':`${Math.floor(seconds/60)}:${String(seconds%60).padStart(2,'0')}`}</span>{phase==='recording'||phase==='recorded'?<button type="button" className="dictation-confirm" aria-label="完成语音输入" title="完成并转写" onClick={()=>finish(false)}><Check size={18}/></button>:null}{phase==='recording'||phase==='recorded'?<button type="button" className="dictation-confirm" aria-label="转写并发送" title="转写并发送" onClick={()=>finish(true)}><ArrowUp size={18}/></button>:null}</div>
 else if(phase==='unavailable'||phase==='failed')status=<div className="dictation-feedback" role="status"><span>{message}</span>{phase==='unavailable'?<button type="button" onClick={()=>{update('idle');props.onConfigure()}}>设置语音输入</button>:<><button type="button" onClick={()=>void start()}>重试</button><button type="button" onClick={props.onRecords}>语音记录</button></>}<button type="button" className="dictation-icon" aria-label="关闭语音提示" onClick={()=>update('idle')}><X size={14}/></button></div>
 return <><button ref={trigger} type="button" className="tool-button dictation-trigger" aria-label="语音输入" title="语音输入" disabled={props.disabled||busy} onClick={()=>void start()}><Mic size={18}/></button>{props.target&&status?createPortal(status,props.target):null}</>
}
