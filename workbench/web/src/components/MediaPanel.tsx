import {useEffect,useRef,useState} from 'react'
import {devApi,devBody,type DevScope} from '../lib/developer'
import {subscribeSharedGlobalEvents} from '../lib/global-events'
import {uploadAttachments} from '../lib/attachments'
import {AttachmentList} from './Attachments'
import {MEDIA_CHANGED,mediaConfiguration,type MediaConfiguration} from './MediaSettings'
import '../media.css'
import {acquireVoiceLease,ownsVoiceLease,releaseVoiceLease} from '../lib/voice-lease'
type Receipt={id:string;request_id:string;kind:string;status:string;error?:string;deleted?:boolean;result?:{text?:string;data?:string;mime_type?:string;attachment?:{id:string}}}
type Props={projectId:string;threadId:string|null;disabled:boolean;onTranscript:(text:string)=>void;onReference:(text:string,attachments?:{id:string}[])=>void;assistantText?:string;embedded?:boolean;visible?:boolean}
async function base64(blob:Blob){return new Promise<string>((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(String(reader.result).split(',')[1]);reader.onerror=()=>reject(Error('无法读取媒体文件'));reader.readAsDataURL(blob)})}
async function identifier(project:string,thread:string,request:string){return [...new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(`${project}:${thread}:${request}`)))].map(v=>v.toString(16).padStart(2,'0')).join('')}
function AudioResult({data}:{data?:string}){
 const [url,setUrl]=useState('')
 useEffect(()=>{if(!data){setUrl('');return};const bytes=Uint8Array.from(atob(data),c=>c.charCodeAt(0)),url=URL.createObjectURL(new Blob([bytes],{type:'audio/wav'}));setUrl(url);return()=>URL.revokeObjectURL(url)},[data])
 return url?<audio controls preload="metadata" src={url} aria-label="AI生成的语音"/>:null
}
export function MediaPanel({projectId,threadId,disabled,onTranscript,onReference,assistantText,embedded=false,visible=true}:Props){
 const scope:DevScope={projectId,threadId}
 const [open,setOpen]=useState(embedded),[config,setConfig]=useState<MediaConfiguration>(),[root,setRoot]=useState(''),[fingerprint,setFingerprint]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(false),[activeId,setActiveId]=useState(''),[receipts,setReceipts]=useState<Receipt[]>([])
 const [recording,setRecording]=useState(false),[audio,setAudio]=useState<{blob:Blob;duration:number;url:string}>(),[speech,setSpeech]=useState(''),[prompt,setPrompt]=useState(''),[image,setImage]=useState<{id:string}>(),[chosen,setChosen]=useState<Receipt>()
 const panel=useRef<HTMLElement>(null),microphoneLease=useRef<string|undefined>(undefined)
 const releaseMicrophone=(generation=microphoneLease.current)=>{if(!generation)return;if(microphoneLease.current===generation)microphoneLease.current=undefined;void releaseVoiceLease('dictation',generation)}
 const recorder=useRef<MediaRecorder|null>(null),stream=useRef<MediaStream|null>(null),timer=useRef<ReturnType<typeof setTimeout>|undefined>(undefined),alive=useRef(true),working=useRef(false),recordEpoch=useRef(0),operationEpoch=useRef(0),activeOperation=useRef<{id:string;cancelled:boolean;sent:boolean}|undefined>(undefined)
 function stopRecording(){recordEpoch.current++;clearTimeout(timer.current);const previous=recorder.current;recorder.current=null;const selected=stream.current;stream.current=null;if(previous?.state==='recording')previous.stop();selected?.getTracks().forEach(track=>track.stop());releaseMicrophone()}
 useEffect(()=>{alive.current=true;return()=>{alive.current=false;stopRecording()}},[])
 useEffect(()=>{return()=>{if(audio)URL.revokeObjectURL(audio.url)}},[audio])
 useEffect(()=>{if(!visible){stopRecording();setRecording(false);for(const audio of panel.current?.querySelectorAll('audio')||[])audio.pause()}},[visible])
 useEffect(()=>{if(disabled){stopRecording();setRecording(false)}},[disabled])
 useEffect(()=>{stopRecording();operationEpoch.current++;working.current=false;setBusy(false);setActiveId('');setRecording(false);setChosen(undefined);setImage(undefined);setAudio(undefined);setRoot('');setReceipts([])},[projectId,threadId])
 useEffect(()=>{
  if(!open||!visible)return
  let live=true
  const refresh=()=>{void Promise.all([mediaConfiguration(),devApi(scope,'media')]).then(([config,view])=>{if(live){setConfig(config);setRoot(view.root);setFingerprint(view.project_fingerprint);setReceipts(view.operations)}}).catch(error=>{if(live)setError(String(error))})}
  const refreshReceipts=()=>{if(document.visibilityState==='hidden')return;void devApi(scope,'media').then(view=>{if(live)setReceipts(view.operations)}).catch(()=>{})}
  refresh();window.addEventListener(MEDIA_CHANGED,refresh)
  const unsubscribe=subscribeSharedGlobalEvents({onEvent(event){if(event.kind==='runs_changed'||event.kind==='attention_changed'||event.kind==='resync_required')refreshReceipts()}})
  const poll=window.setInterval(refreshReceipts,5000)
  return()=>{live=false;clearInterval(poll);unsubscribe();window.removeEventListener(MEDIA_CHANGED,refresh)}
 },[open,visible,projectId,threadId])
 async function loadAudio(file:File){
  const epoch=operationEpoch.current
  if(file.size>10_000_000)throw Error('录音最多10 MB')
  const url=URL.createObjectURL(file)
  try{const element=new Audio();element.preload='metadata';const duration=await new Promise<number>((resolve,reject)=>{const timeout=setTimeout(()=>reject(Error('无法确定录音长度')),5000);element.onloadedmetadata=()=>{clearTimeout(timeout);resolve(element.duration)};element.onerror=()=>{clearTimeout(timeout);reject(Error('录音文件无法解码'))};element.src=url});element.removeAttribute('src');element.load();if(!Number.isFinite(duration)||duration<=0||duration>60)throw Error('请选择不超过60秒的录音');if(!alive.current||epoch!==operationEpoch.current){URL.revokeObjectURL(url);return};setAudio({blob:file,duration,url})}catch(error){URL.revokeObjectURL(url);throw error}
 }
 async function record(){
  if(disabled||working.current||!config?.transcription_enabled)return
  if(ownsVoiceLease()){setError('麦克风正在使用中，请先结束语音输入或会话');return}
  const epoch=++recordEpoch.current
  let selected:MediaStream|undefined,next:MediaRecorder|undefined,generation:string|undefined
  const releaseCaptured=()=>{if(generation)releaseMicrophone(generation)}
  try{
   if(!navigator.mediaDevices?.getUserMedia||!globalThis.MediaRecorder)throw Error('当前环境不支持录音，可上传录音文件')
   const lease=await acquireVoiceLease({projectId,threadId:threadId||'',root,projectFingerprint:fingerprint},async()=>{if(epoch===recordEpoch.current){stopRecording();if(alive.current)setRecording(false)}else{if(next?.state==='recording')next.stop();selected?.getTracks().forEach(track=>track.stop());releaseCaptured()}},'dictation')
   generation=lease.generation
   if(!alive.current||epoch!==recordEpoch.current){releaseCaptured();return}
   microphoneLease.current=generation
   selected=await navigator.mediaDevices.getUserMedia({audio:true})
   if(!alive.current||epoch!==recordEpoch.current){selected.getTracks().forEach(track=>track.stop());releaseCaptured();return}
   const capture=selected
   stream.current=capture;const mime=['audio/webm;codecs=opus','audio/mp4','audio/ogg;codecs=opus'].find(type=>MediaRecorder.isTypeSupported(type));const current=new MediaRecorder(capture,mime?{mimeType:mime}:undefined);next=current;const parts:BlobPart[]=[];let size=0,failed=false;const started=performance.now()
   const isCurrent=()=>alive.current&&recorder.current===current&&epoch===recordEpoch.current
   current.onerror=()=>{failed=true;capture.getTracks().forEach(track=>track.stop());if(!isCurrent()){releaseCaptured();return}clearTimeout(timer.current);releaseCaptured();setRecording(false);setError('录音设备中断，请重新录制')}
   current.ondataavailable=event=>{if(!isCurrent())return;size+=event.data.size;parts.push(event.data);if(size>10_000_000&&current.state==='recording')current.stop()}
   current.onstop=()=>{capture.getTracks().forEach(track=>track.stop());releaseCaptured();if(!isCurrent())return;clearTimeout(timer.current);setRecording(false);if(failed)return;if(size>10_000_000){setError('录音超过10 MB，请重新录制');return};const blob=new Blob(parts,{type:current.mimeType});setAudio({blob,duration:Math.min(60,(performance.now()-started)/1000),url:URL.createObjectURL(blob)})}
   recorder.current=current;current.start(250);setRecording(true);setError('');timer.current=setTimeout(()=>{if(current.state==='recording')current.stop()},60000)
  }catch(error){selected?.getTracks().forEach(track=>track.stop());releaseCaptured();if(!alive.current||epoch!==recordEpoch.current)return;clearTimeout(timer.current);setRecording(false);setError(String(error))}
 }
 async function invoke(kind:'transcribe'|'speech'|'generate'|'edit'){
  if(!threadId||!root||disabled||working.current)return
  const epoch=operationEpoch.current
  working.current=true;setBusy(true);setError('')
  try{
   const request_id=crypto.randomUUID(),id=await identifier(projectId,threadId,request_id);const operation={id,cancelled:false,sent:false};activeOperation.current=operation;setActiveId(id)
   const body:Record<string,unknown>={root,confirmed:true,request_id}
   if(kind==='transcribe'){if(!audio)throw Error('请先录制或上传录音');body.data=await base64(audio.blob);body.mime_type=audio.blob.type.split(';')[0];body.duration_seconds=audio.duration}
   else if(kind==='speech')body.text=speech
   else{body.prompt=prompt;if(kind==='edit'){if(!image)throw Error('请选择要编辑的图片');body.attachment_id=image.id}}
   if(operation.cancelled||epoch!==operationEpoch.current||!alive.current)throw Error('已在发送服务请求前停止')
   operation.sent=true
   const receipt:Receipt=await devApi(scope,`media/${kind}`,devBody(scope,body))
   if(alive.current&&epoch===operationEpoch.current){setChosen(receipt);setReceipts(current=>[...current.filter(item=>item.id!==receipt.id),receipt]);if(receipt.status!=='completed')setError(receipt.error||'媒体请求结果尚未确认，不会自动重试')}
  }catch(error){if(alive.current&&epoch===operationEpoch.current)setError(`${String(error)}。请查看请求回执，不会自动重发。`)}
  finally{if(epoch===operationEpoch.current){working.current=false;if(alive.current){setBusy(false);setActiveId('')}}}
 }
 async function cancel(id:string){const epoch=operationEpoch.current,operation=activeOperation.current;if(operation?.id===id){operation.cancelled=true;if(!operation.sent){setError('已在发送服务请求前停止');return}}try{let found=false;for(let attempt=0;attempt<40;attempt++){const view=await devApi(scope,'media');if((view.operations as Receipt[]).some(receipt=>receipt.id===id)){found=true;break};await new Promise(resolve=>setTimeout(resolve,50))};if(!found)throw Error('停止请求尚无回执，请核对请求记录；不会重新发送媒体请求');await devApi(scope,`media/${id}/cancel`,devBody(scope,{}));if(alive.current&&epoch===operationEpoch.current)setError('已请求停止；服务端执行及计费仍需核对回执')}catch(error){if(alive.current&&epoch===operationEpoch.current)setError(String(error))}}
 async function read(receipt:Receipt){const epoch=operationEpoch.current;try{const result=await devApi(scope,`media/${receipt.id}`);if(alive.current&&epoch===operationEpoch.current)setChosen(result)}catch(error){if(alive.current&&epoch===operationEpoch.current)setError(String(error))}}
 async function remove(receipt:Receipt){const epoch=operationEpoch.current;try{const result=await devApi(scope,`media/${receipt.id}/delete`,devBody(scope,{}));if(alive.current&&epoch===operationEpoch.current){setReceipts(current=>current.map(item=>item.id===receipt.id?result:item));if(chosen?.id===receipt.id)setChosen(undefined)}}catch(error){if(alive.current&&epoch===operationEpoch.current)setError(String(error))}}
 async function chooseImage(file:File){const epoch=operationEpoch.current;try{const items=await uploadAttachments(scope,[file]);if(alive.current&&epoch===operationEpoch.current)setImage(items[0])}catch(error){if(alive.current&&epoch===operationEpoch.current)setError(String(error))}}
 return <section ref={panel} className="media-panel" aria-label="语音和图片操作">{!embedded?<button type="button" aria-expanded={open} onClick={()=>{if(open){stopRecording();setRecording(false)}setOpen(value=>!value)}}>{recording?'录音中 · 语音 / 图片':'语音 / 图片'}</button>:null}{open?<div><p>媒体服务仅在点击调用时发送请求，可能计费。语音由 AI 生成；当前采用录音与转写流程。</p>{!threadId?<p>语音输入可直接在输入框使用；其他媒体操作需要先创建聊天。</p>:null}<fieldset disabled={disabled||busy||!threadId||!root}><legend>录音与转写</legend><button type="button" disabled={!config?.transcription_enabled||recording} onClick={()=>void record()}>开始录音</button><button type="button" disabled={!recording} onClick={()=>recorder.current?.stop()}>结束录音</button><label>选择录音<input type="file" accept="audio/webm,audio/wav,audio/mpeg,audio/ogg,audio/mp4" disabled={!config?.transcription_enabled||recording} onChange={event=>{const file=event.target.files?.[0];event.target.value='';if(file)void loadAudio(file).catch(error=>setError(String(error)))}}/></label>{audio?<><audio controls src={audio.url} aria-label="录音预览"/><small>{audio.duration.toFixed(1)} 秒</small></>:null}<button type="button" disabled={!config?.transcription_enabled||!audio||recording} onClick={()=>void invoke('transcribe')}>调用服务转写</button><legend>语音朗读</legend><textarea aria-label="朗读文字" value={speech} maxLength={4000} onChange={event=>setSpeech(event.target.value)}/>{assistantText?<button type="button" onClick={()=>setSpeech(assistantText.slice(0,4000))}>使用最新回答</button>:null}<button type="button" disabled={!config?.speech_enabled||!speech.trim()} onClick={()=>void invoke('speech')}>调用服务生成语音</button><legend>图片生成与编辑</legend><textarea aria-label="图片描述" value={prompt} maxLength={4000} onChange={event=>setPrompt(event.target.value)}/><label>选择编辑图片<input type="file" accept="image/png,image/jpeg" disabled={!config?.image_edit_enabled} onChange={event=>{const file=event.target.files?.[0];event.target.value='';if(file)void chooseImage(file)}}/></label>{image?<AttachmentList scope={scope} items={[image]} onRemove={()=>setImage(undefined)}/>:null}<button type="button" disabled={!config?.image_generation_enabled||!prompt.trim()} onClick={()=>void invoke('generate')}>调用服务生成图片</button><button type="button" disabled={!config?.image_edit_enabled||!image||!prompt.trim()} onClick={()=>void invoke('edit')}>调用服务编辑图片</button></fieldset>{busy?<button type="button" disabled={!activeId} onClick={()=>void cancel(activeId)}>停止媒体请求</button>:null}{!config?.transcription_enabled&&!config?.speech_enabled&&!config?.image_generation_enabled&&!config?.image_edit_enabled?<p>能力默认关闭，请在设置中配置服务并开启需要的能力。</p>:null}{chosen?.status==='completed'&&!chosen.deleted?<section aria-label="媒体结果">{chosen.result?.text?<><pre>{chosen.result.text}</pre><button type="button" disabled={disabled} onClick={()=>onTranscript(chosen.result!.text!)}>加入输入框</button></>:null}<AudioResult data={chosen.result?.data}/>{chosen.result?.attachment?<><AttachmentList scope={scope} items={[chosen.result.attachment]}/><button type="button" disabled={disabled} onClick={()=>onReference('请结合生成的图片继续处理。',[chosen.result!.attachment!])}>图片加入聊天</button></>:null}</section>:null}{error?<p role="alert">{error}</p>:null}<details><summary>媒体请求回执（{receipts.length}）</summary>{receipts.map(receipt=><div key={receipt.id}><span>{receipt.kind} · {receipt.status}{receipt.deleted?' · 结果已删除':''}</span><button type="button" onClick={()=>void read(receipt)}>查看回执</button>{receipt.status==='sent'?<button type="button" onClick={()=>void cancel(receipt.id)}>停止此请求</button>:!receipt.deleted?<button type="button" onClick={()=>void remove(receipt)}>删除媒体结果</button>:null}</div>)}</details></div>:null}</section>
}
