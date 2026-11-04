import {registerDraftFlusher} from './drafts'
import {announceVoiceScope,VOICE_SCREEN_EVENT,type SegmentedVoiceSession,type VoiceState,type VoiceScreen} from './voice-session'
import {releaseVoiceLease,voiceLeaseGeneration} from './voice-lease'
export type VoiceController=Pick<SegmentedVoiceSession,'scope'|'state'|'stop'|'commit'|'interrupt'|'addScreen'|'removeScreen'|'resumePlayback'>
const listeners=new Set<()=>void>()
let current:VoiceController|undefined
const generations=new WeakMap<VoiceController,string|undefined>()
export const voiceHub={
 get session(){return current},
 subscribe(listener:()=>void){listeners.add(listener);return()=>{listeners.delete(listener)}},
 attach(session:VoiceController){if(current?.state.active&&current!==session)throw Error('请先停止另一聊天的语音');if(current?.state.phase==='unknown')throw Error('原聊天语音回执未知，请先返回核对');current=session;generations.set(session,voiceLeaseGeneration());for(const listener of listeners)listener()},
 changed(){if(current){announceVoiceScope(current.scope,current.state.active);if(!current.state.active)void releaseVoiceLease('voice',generations.get(current)).catch(()=>{})}for(const listener of listeners)listener()},
 async stop(){const session=current;if(!session)return;const generation=generations.get(session);await session.stop();if(current===session){this.changed();await releaseVoiceLease('voice',generation)}},
 clearAcknowledged(){if(current?.state.active)throw Error('语音仍在运行');current=undefined;this.changed()},
}
window.addEventListener(VOICE_SCREEN_EVENT,event=>{const screen=(event as CustomEvent<VoiceScreen>).detail;if(!current?.state.active||current.scope.projectId!==screen.projectId||current.scope.threadId!==screen.threadId)return;try{current.addScreen(screen)}catch{ /* The scoped UI reports invalid/expired references. */ }})
window.addEventListener('beforeunload',()=>{void current?.stop()})
registerDraftFlusher('voice-session',async()=>{await voiceHub.stop()})
export const idleVoiceState:VoiceState={active:false,phase:'idle',text:'',answer:'',message:''}
