import {devApi,devBody} from './developer'
import type {VoiceEnvironment,VoiceMicrophone,VoiceReceipt,VoiceScope,VoiceTurn,VoiceRun,VoiceRecovery} from './voice-session'
export function voiceDelay(ms:number,signal:AbortSignal){return new Promise<void>((resolve,reject)=>{if(signal.aborted){reject(new DOMException('Aborted','AbortError'));return}const abort=()=>{clearTimeout(timer);reject(new DOMException('Aborted','AbortError'))};const timer=setTimeout(()=>{signal.removeEventListener('abort',abort);resolve()},ms);signal.addEventListener('abort',abort,{once:true})})}
async function operationId(scope:VoiceScope,id:string){const bytes=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(`${scope.projectId}:${scope.threadId}:${id}`));return [...new Uint8Array(bytes)].map(byte=>byte.toString(16).padStart(2,'0')).join('')}
function encoded(blob:Blob){return new Promise<string>((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(String(reader.result).split(',')[1]);reader.onerror=()=>reject(Error('录音读取失败'));reader.readAsDataURL(blob)})}
async function media(scope:VoiceScope,id:string,kind:string,body:Record<string,unknown>,signal:AbortSignal){
 if(signal.aborted)throw new DOMException('Aborted','AbortError')
 // Deliberately no POST retry. Cancellation is a separate receipt operation.
 try{return await devApi(scope,`media/${kind}`,{...devBody(scope,{root:scope.root,request_id:id,confirmed:true,...body}),signal}) as VoiceReceipt}
 catch(error){throw Object.assign(Error(`媒体请求未确认：${error}`),{unknown:true})}
}
export async function cancelVoiceMedia(scope:VoiceScope,id:string):Promise<VoiceReceipt|undefined>{
 const key=await operationId(scope,id),signal=AbortSignal.timeout(30000)
 for(let attempt=0;attempt<120;attempt++){
  const view=await devApi(scope,'media',{signal})
  const prior=(view.operations as VoiceReceipt[]).find(item=>item.id===key)
  if(prior){if(prior.status==='sent')return devApi(scope,`media/${key}/cancel`,{...devBody(scope,{}),signal});return prior}
  await new Promise(resolve=>setTimeout(resolve,250))
 }
 return undefined
}
export async function voiceMicrophone(callbacks:Parameters<VoiceEnvironment['microphone']>[0],signal:AbortSignal):Promise<VoiceMicrophone>{
 if(!navigator.mediaDevices?.getUserMedia||!globalThis.MediaRecorder)throw Error('当前环境不支持持续录音')
 const stream=await navigator.mediaDevices.getUserMedia({audio:{echoCancellation:true,noiseSuppression:true,autoGainControl:true}})
 if(signal.aborted){stream.getTracks().forEach(track=>track.stop());throw new DOMException('Aborted','AbortError')}
 let context:AudioContext|undefined,recorder:MediaRecorder|undefined,closed=false,muted=false,discardRecording:(()=>void)|undefined,timer:ReturnType<typeof setInterval>|undefined,started=0,voiceAt=0,lastVoice=0,hits=0,awaitSilence=false
 const close=()=>{if(closed)return;closed=true;clearInterval(timer);signal.removeEventListener('abort',close);if(recorder?.state==='recording')recorder.stop();stream.getTracks().forEach(track=>track.stop());void context?.close().catch(()=>{})}
 const fail=(error:unknown)=>{if(closed)return;close();callbacks.error(error)}
 const finish=()=>{if(recorder?.state==='recording')recorder.stop()}
 const begin=()=>{
  if(closed||muted||recorder)return
  const mime=['audio/webm;codecs=opus','audio/mp4','audio/ogg;codecs=opus'].find(value=>MediaRecorder.isTypeSupported(value))
  const next=new MediaRecorder(stream,mime?{mimeType:mime}:undefined),chunks:BlobPart[]=[];let bytes=0,discarded=false
  discardRecording=()=>{discarded=true}
  started=performance.now();voiceAt=0;lastVoice=0;hits=0;recorder=next
  next.ondataavailable=event=>{chunks.push(event.data);bytes+=event.data.size;if(bytes>10000000)fail(Error('录音超过10 MB，已释放麦克风'))}
  next.onerror=()=>fail(Error('麦克风/录音设备中断；请显式重新连接'))
  next.onstop=()=>{if(recorder===next){recorder=undefined;discardRecording=undefined}if(closed)return;const duration=Math.min(60,(performance.now()-started)/1000),spoken=voiceAt>0;const blob=new Blob(chunks,{type:next.mimeType||'audio/webm'});begin();if(!muted&&!discarded&&spoken&&blob.size&&blob.size<=10000000)callbacks.utterance(blob,duration)}
  next.start(250)
 }
 try{
  context=new AudioContext();await context.resume();const source=context.createMediaStreamSource(stream),analyser=context.createAnalyser();analyser.fftSize=2048;source.connect(analyser);const samples=new Float32Array(analyser.fftSize)
  begin();timer=setInterval(()=>{
   if(closed||muted||recorder?.state!=='recording')return
   analyser.getFloatTimeDomainData(samples);let sum=0;for(const sample of samples)sum+=sample*sample
   const loud=Math.sqrt(sum/samples.length)>0.025,now=performance.now()
   if(awaitSilence){if(!loud)awaitSilence=false;return}
   if(loud){hits++;lastVoice=now;if(!voiceAt&&hits>=3){voiceAt=now;callbacks.speech()}}else hits=0
   if(voiceAt&&now-lastVoice>900||now-started>=30000)finish()
  },50)
  stream.getTracks().forEach(track=>track.addEventListener('ended',()=>{if(!closed)fail(Error('麦克风权限被撤销或设备断开'))}))
  signal.addEventListener('abort',close,{once:true});if(signal.aborted)close()
  return {close,commit:()=>{if(!muted&&voiceAt){awaitSilence=true;finish()}},setMuted:value=>{if(closed||muted===value)return;muted=value;stream.getAudioTracks().forEach(track=>{track.enabled=!value});voiceAt=0;hits=0;lastVoice=0;awaitSilence=false;if(value){discardRecording?.();finish()}else if(!recorder)begin()}}
 }catch(error){close();throw error}
}
export function voicePlayback(data:string,signal:AbortSignal,controls?:{muted:boolean;onAudio?:(audio:HTMLAudioElement|undefined)=>void}){return new Promise<void>((resolve,reject)=>{
 if(signal.aborted){reject(new DOMException('Aborted','AbortError'));return}
 const bytes=Uint8Array.from(atob(data),value=>value.charCodeAt(0)),url=URL.createObjectURL(new Blob([bytes],{type:'audio/wav'})),audio=new Audio(url)
 audio.muted=controls?.muted??false;controls?.onAudio?.(audio)
 let settled=false
 const done=(error?:unknown)=>{if(settled)return;settled=true;signal.removeEventListener('abort',abort);controls?.onAudio?.(undefined);audio.pause();audio.removeAttribute('src');audio.load();URL.revokeObjectURL(url);error?reject(error):resolve()}
 const abort=()=>done(new DOMException('Aborted','AbortError'));signal.addEventListener('abort',abort,{once:true});audio.onended=()=>done();audio.onerror=()=>done(Error('AI语音播放失败'));void audio.play().catch(done)
})}
export function browserVoiceEnvironment(turn:(request:VoiceTurn)=>Promise<{runId:string}>,cancelTurn:(scope:VoiceScope,id:string)=>Promise<void>,persist:(recovery:VoiceRecovery)=>Promise<void>):VoiceEnvironment{
 let speakerMuted=false,audio:HTMLAudioElement|undefined
 return {id:()=>crypto.randomUUID(),now:()=>Date.now(),delay:voiceDelay,microphone:voiceMicrophone,
  transcribe:async(scope,id,blob,duration,signal)=>{const data=await encoded(blob);return media(scope,id,'transcribe',{data,mime_type:blob.type.split(';')[0],duration_seconds:duration},signal)},
  speak:(scope,id,text,signal)=>media(scope,id,'speech',{text},signal),cancelMedia:cancelVoiceMedia,turn,cancelTurn,
  readRun:async(scope,id,signal)=>{const response=await fetch(`/api/runs/${encodeURIComponent(id)}`,{signal:AbortSignal.any([signal,AbortSignal.timeout(5000)]),cache:'no-store'});if(!response.ok)throw Error('无法读取原聊天运行');return response.json() as Promise<VoiceRun>},play:(data,signal)=>voicePlayback(data,signal,{muted:speakerMuted,onAudio:value=>{audio=value}}),setSpeakerMuted:muted=>{speakerMuted=muted;if(audio)audio.muted=muted},persist}
}
