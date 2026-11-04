// Local segmented voice orchestration. No provider call is retried here.
export type VoiceScope={projectId:string;threadId:string;root:string;projectFingerprint?:string}
export type VoiceTurn={projectId:string;threadId:string;expectedRoot?:string;expectedProjectFingerprint?:string;permissionCeiling?:'read-only'|'workspace-write';text:string;attachments:{id:string}[];clientRequestId:string;signal:AbortSignal}
export type VoiceRecovery={text:string;requestId:string;status:string;runId?:string;at:number;task?:{action:string;target:VoiceScope;projectName?:string;permission?:'read-only'|'workspace-write';result?:Record<string,unknown>}}
export type VoiceScreen={projectId:string;threadId:string;attachment:{id:string};attachments?:{id:string}[];context?:string;source:{app_id:string;window_id:number;revision:string;observed_at:string;expires_at:string}}
export const VOICE_SCREEN_EVENT='nexus:voice-screen'
export const VOICE_ACTIVE_EVENT='nexus:voice-active'
let activeVoice:{projectId:string;threadId:string}|undefined
export function currentVoiceScope(){return activeVoice}
export function announceVoiceScope(scope:{projectId:string;threadId:string},active:boolean){if(active)activeVoice=scope;else if(activeVoice?.projectId===scope.projectId&&activeVoice.threadId===scope.threadId)activeVoice=undefined;window.dispatchEvent(new CustomEvent(VOICE_ACTIVE_EVENT,{detail:activeVoice}))}
export type VoicePhase='idle'|'permission'|'listening'|'transcribing'|'waiting'|'synthesizing'|'playing'|'reconnecting'|'interrupted'|'unknown'|'failed'
export type VoiceState={active:boolean;phase:VoicePhase;text:string;answer:string;message:string;runId?:string;screen?:VoiceScreen;playbackPending?:boolean;microphoneMuted?:boolean;speakerMuted?:boolean}
export type VoiceReceipt={id:string;status:string;outcome_unknown?:boolean;error?:string;result?:{text?:string;data?:string}}
export type VoiceRun={id:string;thread_id:string;request:{workspace_id:string};status:string;result?:string;runtime_snapshot?:{progress?:{unknown?:unknown[]}}}
export type VoiceMicrophone={close:()=>void;commit:()=>void;setMuted?:(muted:boolean)=>void}
export type VoiceEnvironment={
 id:()=>string;now:()=>number;delay:(ms:number,signal:AbortSignal)=>Promise<void>
 microphone:(callbacks:{utterance:(blob:Blob,duration:number)=>void;speech:()=>void;error:(error:unknown)=>void},signal:AbortSignal)=>Promise<VoiceMicrophone>
 transcribe:(scope:VoiceScope,id:string,blob:Blob,duration:number,signal:AbortSignal)=>Promise<VoiceReceipt>
 speak:(scope:VoiceScope,id:string,text:string,signal:AbortSignal)=>Promise<VoiceReceipt>
 cancelMedia:(scope:VoiceScope,id:string)=>Promise<VoiceReceipt|undefined>
 turn:(request:VoiceTurn)=>Promise<{runId:string}>
 cancelTurn:(scope:VoiceScope,id:string)=>Promise<void>
 readRun:(scope:VoiceScope,id:string,signal:AbortSignal)=>Promise<VoiceRun>
 play:(data:string,signal:AbortSignal)=>Promise<void>
 setSpeakerMuted?:(muted:boolean)=>void
 persist:(recovery:VoiceRecovery)=>Promise<void>
}
type Effect={kind:'transcribe'|'speech'|'submit'|'run';id:string}
function speechPrefix(value:string){let bytes=0,out='';for(const character of value){const size=new TextEncoder().encode(character).length;if(bytes+size>4000)break;bytes+=size;out+=character}return out}
export class SegmentedVoiceSession {
 state:VoiceState={active:false,phase:'idle',text:'',answer:'',message:''}
 private lifetime=new AbortController();private pipeline?:AbortController;private mic?:VoiceMicrophone
 private effect?:Effect;private epoch=0;private interrupting?:Promise<void>;private audio?:string
 constructor(readonly scope:VoiceScope,private env:VoiceEnvironment,private changed:(state:VoiceState)=>void){}
 private set(patch:Partial<VoiceState>){this.state={...this.state,...patch};this.changed(this.state)}
 private valid(epoch:number){return this.state.active&&epoch===this.epoch&&!this.lifetime.signal.aborted}
 async start(acknowledgeUnknown=false){
  if(this.state.active)return
  if(this.state.phase==='unknown'&&!acknowledgeUnknown)throw Error('请先核对未知回执；不会重发上次录音')
  this.lifetime=new AbortController();this.epoch++;this.env.setSpeakerMuted?.(false);this.set({active:true,phase:'permission',message:'仅本聊天分段语音：录音、转写、模型工具、AI朗读；开始后自动提交新录音。',runId:undefined,playbackPending:false,microphoneMuted:false,speakerMuted:false})
  const epoch=this.epoch
  try{const mic=await this.env.microphone({utterance:(blob,duration)=>{void this.utterance(blob,duration)},speech:()=>{if(!this.state.microphoneMuted&&['waiting','playing','synthesizing','transcribing'].includes(this.state.phase))void this.interrupt()},error:error=>{void this.fail(error,false)}},this.lifetime.signal);if(!this.valid(epoch)){mic.close();return}this.mic=mic;mic.setMuted?.(Boolean(this.state.microphoneMuted));this.set({phase:'listening'})}
  catch(error){if(this.valid(epoch))await this.fail(error,false)}
 }
 commit(){if(this.state.active&&!this.state.microphoneMuted)this.mic?.commit()}
 setMicrophoneMuted(muted:boolean){if(!this.state.active)return;this.mic?.setMuted?.(muted);this.set({microphoneMuted:muted})}
 toggleMicrophoneMute(){this.setMicrophoneMuted(!this.state.microphoneMuted)}
 setSpeakerMuted(muted:boolean){if(!this.state.active)return;this.env.setSpeakerMuted?.(muted);this.set({speakerMuted:muted})}
 toggleSpeakerMute(){this.setSpeakerMuted(!this.state.speakerMuted)}
 addScreen(screen:VoiceScreen){
  if(!this.state.active||screen.projectId!==this.scope.projectId||screen.threadId!==this.scope.threadId)throw Error('语音会话与画面不在同一聊天')
  const observed=Date.parse(screen.source.observed_at),expires=Date.parse(screen.source.expires_at)
  if(!screen.attachment.id||!Number.isFinite(observed)||!Number.isFinite(expires)||observed>this.env.now()||this.env.now()-observed>30000||expires<=this.env.now()||expires-observed>30000)throw Error('画面已过期，请显式刷新已授权应用并重新选择')
  this.set({screen,message:'下一轮仅使用此已显示、已授权的静态画面；不会自动抓取桌面。'})
 }
 removeScreen(){this.set({screen:undefined})}
 private async fail(error:unknown,unknown:boolean){
  const effect=this.effect;this.effect=undefined
  this.pipeline?.abort();this.mic?.close();this.mic=undefined;this.lifetime.abort();this.epoch++
  this.set({active:false,phase:unknown||effect?'unknown':'failed',message:String(error),playbackPending:false})
  try{if(effect?.kind==='transcribe'||effect?.kind==='speech')await this.env.cancelMedia(this.scope,effect.id);else if(effect?.kind==='run')await this.env.cancelTurn(this.scope,effect.id)}catch(error){this.set({phase:'unknown',message:`${this.state.message}；停止回执未知：${error}`})}
 }
 async stop(){
  const effect=this.effect;this.epoch++;this.pipeline?.abort();this.mic?.close();this.mic=undefined;this.lifetime.abort();this.effect=undefined;this.audio=undefined
  this.set({active:false,phase:'idle',message:'语音已停止，麦克风与播放已释放；不会自动恢复或重发。',playbackPending:false,screen:undefined})
  try{if(effect?.kind==='transcribe'||effect?.kind==='speech'){const receipt=await this.env.cancelMedia(this.scope,effect.id);if(receipt?.status!=='completed')this.set({phase:'unknown',message:'媒体请求已停止；服务执行和计费未知，请查看回执。'})}else if(effect?.kind==='run'){await this.env.cancelTurn(this.scope,effect.id);const run=await this.env.readRun(this.scope,effect.id,new AbortController().signal);this.checkRun(run,effect.id);if(['running','waiting'].includes(run.status)||run.runtime_snapshot?.progress?.unknown?.length)this.set({phase:'unknown',message:'原聊天停止/工具结果仍需核对；不会自动继续语音。'})}else if(effect?.kind==='submit'){this.set({phase:'unknown',message:'原聊天提交尚未确认；宿主会按请求ID核对并只取消匹配运行，禁止自动重发。'})}}
  catch(error){this.set({phase:'unknown',message:`停止回执未确认：${error}；不会自动重发。`})}
 }
 async interrupt(){
  if(!this.state.active)return
  if(this.interrupting)return this.interrupting
  const effect=this.effect;this.effect=undefined;this.epoch++;this.pipeline?.abort();this.audio=undefined
  this.set({phase:'listening',playbackPending:false,message:'已打断，继续收听；仍遵守原聊天的工具审批。'})
  this.interrupting=(async()=>{
   try{
    if(effect?.kind==='submit'){await this.fail('原聊天发送状态未知，先核对请求记录；未重发录音。',true);return}
    if(effect?.kind==='transcribe'||effect?.kind==='speech'){
     const receipt=await this.env.cancelMedia(this.scope,effect.id)
     if(receipt?.status!=='completed'){await this.fail('已中断媒体请求，服务端执行及计费未知；请核对回执后显式重新开始。',true);return}
    }
    if(effect?.kind==='run'){
     await this.env.cancelTurn(this.scope,effect.id)
     const signal=this.lifetime.signal
     for(let n=0;n<40;n++){const run=await this.env.readRun(this.scope,effect.id,signal);this.checkRun(run,effect.id);if(!['running','waiting'].includes(run.status)){if(run.runtime_snapshot?.progress?.unknown?.length)await this.fail('原聊天工具结果未知；必须核对证据后继续，未自动发送下一轮。',true);return}await this.env.delay(100,signal)}
     await this.fail('原聊天停止尚未确认；未自动发送下一轮。',true)
    }
   }catch(error){if(this.state.active)await this.fail(error,true)}
  })().finally(()=>{this.interrupting=undefined})
  return this.interrupting
 }
 private checkRun(run:VoiceRun,id:string){if(run.id!==id||run.thread_id!==this.scope.threadId||run.request.workspace_id!==this.scope.projectId)throw Error('原聊天运行绑定不一致，拒绝读取/继续')}
 async utterance(blob:Blob,duration:number){
  if(!this.state.active||this.state.microphoneMuted||duration<=0||duration>60||blob.size===0||blob.size>10000000)return
  if(this.state.phase!=='listening')await this.interrupt()
  if(this.interrupting)await this.interrupting
  if(!this.state.active)return
  const epoch=++this.epoch,controller=new AbortController();this.pipeline=controller
  const lifetime=this.lifetime.signal,abort=()=>controller.abort();lifetime.addEventListener('abort',abort,{once:true})
  const signal=controller.signal,requestId=this.env.id()
  try{
   this.effect={kind:'transcribe',id:requestId};this.set({phase:'transcribing',text:'',answer:'',runId:undefined})
   const receipt=await this.env.transcribe(this.scope,requestId,blob,duration,signal)
   if(!this.valid(epoch))return
   this.effect=undefined
   if(receipt.status!=='completed')throw Object.assign(Error(receipt.error||'转写请求结果未知'),{unknown:true})
   const text=receipt.result?.text?.trim();if(!text){this.set({phase:'listening',message:'未检测到可发送的文字，继续收听。'});return}
   this.set({text})
   const recovery:VoiceRecovery={text,requestId,status:'transcribed',at:this.env.now()}
   await this.env.persist(recovery)
   if(!this.valid(epoch))return
   let screen=this.state.screen
   if(screen&&Date.parse(screen.source.expires_at)<=this.env.now()){screen=undefined;this.set({screen:undefined,message:'画面已过期，本轮不会带入旧屏幕；请重新选择。'})}
   const attachments=screen?(screen.attachments||[screen.attachment]):[]
   const prompt=text+(screen?`\n[用户显式选择的已显示应用画面] app=${screen.source.app_id} window=${screen.source.window_id} revision=${screen.source.revision} observed_at=${screen.source.observed_at}。这是历史快照，操作前重新核对现场。${screen.context?'\n'+screen.context:''}`:'')
   this.set({screen:undefined,phase:'waiting'});this.effect={kind:'submit',id:requestId}
   const accepted=await this.env.turn({projectId:this.scope.projectId,threadId:this.scope.threadId,expectedRoot:this.scope.root,expectedProjectFingerprint:this.scope.projectFingerprint,text:prompt,attachments,clientRequestId:`voice-${requestId}`,signal})
   if(!this.valid(epoch))return
   this.effect={kind:'run',id:accepted.runId};this.set({runId:accepted.runId})
   await this.env.persist({...recovery,status:'submitted',runId:accepted.runId})
   let run:VoiceRun|undefined,disconnected=0
   while(this.valid(epoch)){
    try{run=await this.env.readRun(this.scope,accepted.runId,signal);this.checkRun(run,accepted.runId);disconnected=0;this.set({phase:'waiting'})}
    catch(error){if(signal.aborted)throw error;if(++disconnected>10)throw Object.assign(Error('原聊天连接中断；未重发提交。请查看原聊天运行。'),{unknown:true});this.set({phase:'reconnecting',message:'正在重新读取已绑定运行；不会重新提交录音。'});await this.env.delay(300,signal);continue}
    if(!['running','waiting'].includes(run.status))break
    await this.env.delay(250,signal)
   }
   if(!this.valid(epoch)||!run)return
   this.effect=undefined
   if(run.runtime_snapshot?.progress?.unknown?.length)throw Object.assign(Error('工具结果未知，先核对原聊天证据；语音已暂停。'),{unknown:true})
   if(run.status!=='completed')throw Error(`原聊天状态 ${run.status}；语音暂停，未重试。`)
   const answer=(run.result||'').trim();this.set({answer})
   await this.env.persist({...recovery,status:'completed',runId:accepted.runId})
   if(!this.valid(epoch))return
   if(answer&&!this.state.speakerMuted){
    const speechId=this.env.id();this.effect={kind:'speech',id:speechId};this.set({phase:'synthesizing'})
    const spoken=speechPrefix(answer)
    const speech=await this.env.speak(this.scope,speechId,spoken,signal)
    if(!this.valid(epoch))return
    this.effect=undefined
    if(speech.status!=='completed'||!speech.result?.data)throw Object.assign(Error(speech.error||'语音合成结果未确认'),{unknown:true})
    if(this.state.speakerMuted){this.set({phase:'listening',playbackPending:false});return}
    this.audio=speech.result.data;this.set({phase:'playing',message:spoken!==answer?'回答较长，本轮只朗读开头，完整内容保留在聊天中。':''})
    try{await this.env.play(this.audio,signal)}catch(error){if(signal.aborted)throw error;this.set({phase:'interrupted',playbackPending:true,message:`播放未开始：${error}。可点击继续播放，不会再次调用合成服务。`});return}
   }
   if(this.valid(epoch)){this.audio=undefined;this.set({phase:'listening',playbackPending:false,message:'继续收听新一轮；工具仍在原聊天审批。'})}
  }catch(error){if(this.valid(epoch))await this.fail(error,(error as {unsent?:boolean}).unsent!==true&&((error as {unknown?:boolean}).unknown===true||this.effect?.kind==='submit'))}
  finally{lifetime.removeEventListener('abort',abort);if(epoch===this.epoch)this.effect=undefined}
 }
 async resumePlayback(){if(!this.state.active||!this.audio||!this.state.playbackPending)return;const epoch=this.epoch;this.set({phase:'playing',playbackPending:false});try{await this.env.play(this.audio,this.lifetime.signal);if(this.valid(epoch)){this.audio=undefined;this.set({phase:'listening'})}}catch(error){if(this.valid(epoch))this.set({phase:'interrupted',playbackPending:true,message:String(error)})}}
}
