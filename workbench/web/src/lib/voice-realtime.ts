// GA Realtime WebRTC. API credentials and session configuration stay in Rust.
// Workstation effects are delegated to the existing approved chat, never a second
// ungoverned tools session. No SDP or tool submission is automatically replayed.
import {devApi,devBody} from './developer'
import {voiceDelay,cancelVoiceMedia} from './voice-browser'
import {VoiceTaskBroker,type VoiceTaskEnvironment} from './voice-tasks'
import type {VoiceEnvironment,VoiceRecovery,VoiceScope,VoiceScreen,VoiceState} from './voice-session'
export type RealtimeEnvironment=Pick<VoiceEnvironment,'id'|'now'|'delay'|'turn'|'cancelTurn'|'readRun'|'persist'>&{
 peer:()=>RTCPeerConnection;microphone:()=>Promise<MediaStream>;audio:()=>HTMLAudioElement
 connect:(scope:VoiceScope,id:string,sdp:string,signal:AbortSignal)=>Promise<{status:string;error?:string;result?:{sdp:string;max_seconds:number}}>
 cancelSetup:(scope:VoiceScope,id:string)=>Promise<unknown>
 taskControl?:Pick<VoiceTaskEnvironment,'api'|'permission'|'persist'> & {move:(scope:VoiceScope)=>Promise<void>}
}
export class RealtimeVoiceSession{
 readonly mode='realtime' as const
 state:VoiceState={active:false,phase:'idle',text:'',answer:'',message:''}
 private peer?:RTCPeerConnection;private channel?:RTCDataChannel;private mic?:MediaStream;private audio?:HTMLAudioElement
 private lifetime=new AbortController();private timer?:ReturnType<typeof setTimeout>;private setupId?:string;private runId?:string;private delegation=0;private submitting=false;private seen=new Set<string>();private responseActive=false
 readonly tasks?:VoiceTaskBroker
 constructor(public scope:VoiceScope,private env:RealtimeEnvironment,private changed:(state:VoiceState)=>void){if(env.taskControl)this.tasks=new VoiceTaskBroker(()=>this.scope,{...env.taskControl,id:env.id,turn:env.turn,switch:async scope=>{if(this.runId||this.submitting)throw Object.assign(Error('请先等待绑定聊天任务结束或明确打断，再切换语音'),{noEffect:true});await env.taskControl!.move(scope);this.scope={...scope};this.set({screen:undefined,text:'',answer:'',message:'语音目标已按审阅切换；原聊天内容不会复制到新目标。'})}},()=>this.changed(this.state))}
 private set(patch:Partial<VoiceState>){this.state={...this.state,...patch};this.changed(this.state)}
 private send(event:Record<string,unknown>){if(this.channel?.readyState!=='open')throw Error('Realtime事件连接已断开，不会自动重连');this.channel.send(JSON.stringify(event))}
 private release(){this.tasks?.close();clearTimeout(this.timer);this.lifetime.abort();this.mic?.getTracks().forEach(track=>track.stop());this.mic=undefined;this.channel?.close();this.peer?.close();if(this.audio){this.audio.pause();this.audio.srcObject=null}this.channel=undefined;this.peer=undefined}
 async start(){
  if(this.state.active)return
  if(this.state.phase==='unknown')throw Error('请先核对上次Realtime请求和聊天回执')
  this.lifetime=new AbortController();const signal=this.lifetime.signal
  this.set({active:true,phase:'permission',message:'正在建立流式音频；可能产生供应商费用。工具仍在绑定聊天执行。',microphoneMuted:false,speakerMuted:false})
  try{
   const mic=await this.env.microphone();if(signal.aborted){mic.getTracks().forEach(track=>track.stop());return}this.mic=mic
   const peer=this.env.peer();this.peer=peer;this.audio=this.env.audio();this.audio.autoplay=true;this.audio.muted=Boolean(this.state.speakerMuted)
   peer.addEventListener('track',event=>{if(!this.state.active||!this.audio)return;this.audio.srcObject=event.streams[0]||new MediaStream([event.track]);void this.audio.play().catch(()=>this.set({playbackPending:true,message:'音频已到达，请点击继续播放'}))})
   for(const track of mic.getAudioTracks()){track.enabled=!this.state.microphoneMuted;peer.addTrack(track,mic);track.addEventListener('ended',()=>{if(this.state.active)void this.fail('麦克风设备中断',true)})}
   const channel=peer.createDataChannel('oai-events');this.channel=channel
   channel.addEventListener('message',event=>{if(typeof event.data!=='string'||event.data.length>200000){void this.fail('Realtime事件无效或过大',true);return}try{void this.receive(JSON.parse(event.data)).catch(error=>this.fail(String(error),true))}catch{void this.fail('Realtime事件不是JSON',true)}})
   channel.addEventListener('open',()=>{if(this.state.active)this.set({phase:'listening',message:'流式语音已连接；停止按钮会释放麦克风和连接。'})})
   channel.addEventListener('close',()=>{if(this.state.active)void this.fail('Realtime连接断开；服务终态/计费需核对，未自动重连',true)})
   peer.addEventListener('connectionstatechange',()=>{if(this.state.active&&['failed','closed'].includes(peer.connectionState))void this.fail('Realtime媒体连接中断',true)})
   const offer=await peer.createOffer();await peer.setLocalDescription(offer)
   await this.iceComplete(peer,signal)
   if(signal.aborted)return
   const sdp=peer.localDescription?.sdp;if(!sdp)throw Error('没有WebRTC SDP offer')
   this.setupId=this.env.id();const receipt=await this.env.connect(this.scope,this.setupId,sdp,signal)
   if(signal.aborted)return
   if(receipt.status!=='completed'||!receipt.result?.sdp)throw Error(receipt.error||'Realtime连接请求未确认')
   this.setupId=undefined
   await peer.setRemoteDescription({type:'answer',sdp:receipt.result.sdp})
   const seconds=receipt.result.max_seconds;if(!Number.isFinite(seconds)||seconds<30||seconds>900)throw Error('Realtime时长上限无效')
   this.timer=setTimeout(()=>void this.stop(),seconds*1000)
  }catch(error){if(this.state.active)await this.fail(String(error),Boolean(this.setupId))}
 }
 private async iceComplete(peer:RTCPeerConnection,signal:AbortSignal){
  if(peer.iceGatheringState==='complete')return
  await new Promise<void>((resolve,reject)=>{const done=(error?:unknown)=>{clearTimeout(timer);signal.removeEventListener('abort',abort);peer.removeEventListener('icegatheringstatechange',changed);error?reject(error):resolve()},abort=()=>done(new DOMException('Aborted','AbortError')),changed=()=>{if(peer.iceGatheringState==='complete')done()},timer=setTimeout(()=>done(Error('WebRTC候选收集超时')),10000);peer.addEventListener('icegatheringstatechange',changed);signal.addEventListener('abort',abort,{once:true});if(signal.aborted)abort();else changed()})
 }
 private async receive(event:Record<string,unknown>){
  if(!this.state.active)return
  if(event.type==='error'){const error=event.error as {code?:string;message?:string}|undefined;if(error?.code==='response_cancel_not_active')return;throw Error(error?.message||'Realtime服务错误')}
  if(event.type==='conversation.item.input_audio_transcription.completed')this.set({text:String(event.transcript||'').slice(0,120000)})
  if(event.type==='response.created'){this.responseActive=true;this.set({phase:'playing',answer:''})}
  if(event.type==='response.output_audio_transcript.delta')this.set({answer:(this.state.answer+String(event.delta||'')).slice(0,120000)})
  if(event.type==='response.done'){this.responseActive=false;if(!this.runId&&!this.submitting)this.set({phase:'listening'})}
  if(event.type==='input_audio_buffer.speech_started'&&(this.runId||this.submitting))await this.interrupt()
  if(event.type==='response.function_call_arguments.done')await this.delegate(event)
 }
 private async delegate(event:Record<string,unknown>){
  const callId=event.call_id;if(typeof callId!=='string'||callId.length>200||this.seen.has(callId))return
  this.seen.add(callId);if(this.seen.size>500)throw Error('Realtime调用数量超过上限')
  const reply=(output:unknown)=>{this.send({type:'conversation.item.create',item:{type:'function_call_output',call_id:callId,output:JSON.stringify(output)}});this.send({type:'response.create'})}
  if(event.name!=='run_task'){if(!this.tasks){reply({error:'Task coordination is unavailable on this host.'});return}try{const result=await this.tasks.call(String(event.name),JSON.parse(String(event.arguments||'{}')),this.lifetime.signal);if(this.state.active)reply(result)}catch(error){if(this.state.active)reply({error:String(error),no_replay:true})}return}
  if(this.runId||this.submitting){reply({error:'The bound task is still running. Wait for it or interrupt before another request.'});return}
  const args=JSON.parse(String(event.arguments||'{}'));if(typeof args.prompt!=='string'||!args.prompt.trim()||args.prompt.length>120000)throw Error('Realtime委派请求无效')
  const boundScope={...this.scope},requestId=this.env.id(),recovery:VoiceRecovery={text:args.prompt,requestId,status:'transcribed',at:this.env.now()}
  await this.env.persist(recovery);if(!this.state.active)return
  const screen=this.state.screen&&Date.parse(this.state.screen.source.expires_at)>this.env.now()?this.state.screen:undefined
  const text=args.prompt+(screen?'\n'+(screen.context||`用户选择的历史画面 ${screen.source.app_id} ${screen.source.revision}`):'')
  const delegation=++this.delegation
  this.submitting=true;this.set({text:args.prompt,phase:'waiting',screen:undefined})
  try{
   const accepted=await this.env.turn({projectId:boundScope.projectId,threadId:boundScope.threadId,expectedRoot:boundScope.root,expectedProjectFingerprint:boundScope.projectFingerprint,text,attachments:screen?(screen.attachments||[screen.attachment]):[],clientRequestId:'voice-'+requestId,signal:this.lifetime.signal})
   if(!this.state.active){await this.env.cancelTurn(boundScope,accepted.runId);return}this.runId=accepted.runId;this.submitting=false;this.set({runId:this.runId});await this.env.persist({...recovery,status:'submitted',runId:this.runId})
   while(this.state.active&&this.runId){const id:string=this.runId,run=await this.env.readRun(boundScope,id,this.lifetime.signal);if(this.runId!==id||!this.state.active)break;if(run.id!==id||run.thread_id!==boundScope.threadId||run.request.workspace_id!==boundScope.projectId)throw Error('委派回执不属于绑定聊天');if(!['running','waiting'].includes(run.status)){if(run.runtime_snapshot?.progress?.unknown?.length)throw Error('原聊天工具结果未知，请先核对证据');await this.env.persist({...recovery,status:run.status,runId:id});if(this.runId!==id||!this.state.active)break;reply({status:run.status,result:(run.result||'').slice(0,20000)});this.runId=undefined;break}await this.env.delay(250,this.lifetime.signal)}
  }catch(error){if(this.state.active)throw error}
  finally{if(this.delegation===delegation)this.submitting=false}
 }
 commit(){if(this.state.active&&!this.state.microphoneMuted)this.send({type:'input_audio_buffer.commit'})}
 setMicrophoneMuted(muted:boolean){if(!this.state.active)return;this.mic?.getAudioTracks().forEach(track=>{track.enabled=!muted});if(muted&&this.channel?.readyState==='open')this.send({type:'input_audio_buffer.clear'});this.set({microphoneMuted:muted})}
 toggleMicrophoneMute(){this.setMicrophoneMuted(!this.state.microphoneMuted)}
 setSpeakerMuted(muted:boolean){if(!this.state.active)return;if(this.audio)this.audio.muted=muted;this.set({speakerMuted:muted})}
 toggleSpeakerMute(){this.setSpeakerMuted(!this.state.speakerMuted)}
 addScreen(screen:VoiceScreen){const observed=Date.parse(screen.source.observed_at),expires=Date.parse(screen.source.expires_at);if(screen.projectId!==this.scope.projectId||screen.threadId!==this.scope.threadId||!screen.attachment.id||!Number.isFinite(observed)||!Number.isFinite(expires)||observed>this.env.now()||this.env.now()-observed>30000||expires<=this.env.now()||expires-observed>30000)throw Error('画面不属于语音聊天或已经过期');this.set({screen})}
 removeScreen(){this.set({screen:undefined})}
 async resumePlayback(){if(this.audio){await this.audio.play();this.set({playbackPending:false})}}
 async interrupt(){
  if(!this.state.active)return
  if(this.responseActive){this.send({type:'response.cancel'});this.responseActive=false}
  this.send({type:'output_audio_buffer.clear'})
  if(this.submitting){await this.fail('原聊天发送状态未确认，请先核对请求回执',true);return}
  if(this.runId){const id=this.runId;await this.env.cancelTurn(this.scope,id);const run=await this.env.readRun(this.scope,id,this.lifetime.signal);if(run.id!==id||run.thread_id!==this.scope.threadId||run.request.workspace_id!==this.scope.projectId||['running','waiting'].includes(run.status)||run.runtime_snapshot?.progress?.unknown?.length){await this.fail('原聊天停止尚未确认，请核对后继续',true);return}this.runId=undefined}
  this.set({phase:'listening'})
 }
 async stop(){if(!this.state.active)return;const setup=this.setupId,run=this.runId,submitting=this.submitting;this.set({active:false,phase:submitting?'unknown':'idle',message:'Realtime连接与麦克风已关闭；供应商计费终态尚未由本地确认。',screen:undefined});this.release();if(setup)try{const receipt=await this.env.cancelSetup(this.scope,setup) as {status?:string}|undefined;if(receipt?.status!=='completed')this.set({phase:'unknown'})}catch{this.set({phase:'unknown'})}if(run)try{await this.env.cancelTurn(this.scope,run);const receipt=await this.env.readRun(this.scope,run,new AbortController().signal);if(receipt.id!==run||receipt.thread_id!==this.scope.threadId||['running','waiting'].includes(receipt.status)||receipt.runtime_snapshot?.progress?.unknown?.length)this.set({phase:'unknown'})}catch{this.set({phase:'unknown'})}}
 private async fail(message:string,unknown:boolean){await this.stop();this.set({active:false,phase:unknown?'unknown':'failed',message})}
}
export function browserRealtimeEnvironment(base:VoiceEnvironment):RealtimeEnvironment{
 return {...base,delay:voiceDelay,peer:()=>new RTCPeerConnection(),microphone:()=>navigator.mediaDevices.getUserMedia({audio:{echoCancellation:true,noiseSuppression:true,autoGainControl:true}}),audio:()=>new Audio(),connect:(scope,id,sdp,signal)=>devApi(scope,'media/realtime',{...devBody(scope,{root:scope.root,request_id:id,confirmed:true,sdp}),signal}),cancelSetup:cancelVoiceMedia}
}
