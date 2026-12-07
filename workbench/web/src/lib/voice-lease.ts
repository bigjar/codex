import {useEffect,useState} from 'react'
import type {VoiceScope} from './voice-session'
export type VoiceLease={status:string;instance_id:string;generation:string;lease_token?:string;project_id:string;thread_id:string;root:string;project_fingerprint?:string;purpose?:'voice'|'dictation';title?:string;expires_at:string}
const instance=crypto.randomUUID(),listeners=new Set<()=>void>()
let held:VoiceLease|undefined,view:VoiceLease|undefined,timer:ReturnType<typeof setInterval>|undefined,poll:ReturnType<typeof setInterval>|undefined,releasing:Promise<void>|undefined,busy=false,acquiring=false,lost:()=>Promise<void>=async()=>{}
function publish(value?:VoiceLease){view=value?.status==='released'?undefined:value;for(const listener of listeners)listener()}
async function api(body?:unknown){const response=await fetch('/api/runtime/voice-lease',{...(body?{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)}:{}),cache:'no-store',signal:AbortSignal.timeout(3000)});const value=await response.json();if(!response.ok)throw Error(value.detail||'语音所有权核对失败');return value as {acquired?:boolean;lease?:VoiceLease}}
export async function refreshVoiceLease(){const value=await api();publish(value.lease);return value.lease}
export function useVoiceLease() {
  const [value, setValue] = useState(view)
  useEffect(() => {
    const listener = () => setValue(view)
    const sync = () => {
      if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return
      void refreshVoiceLease().catch(() => {})
    }
    listeners.add(listener)
    sync()
    if (!poll) poll = setInterval(sync, 2000)
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', sync)
    }
    return () => {
      listeners.delete(listener)
      if (typeof document !== 'undefined') {
        document.removeEventListener('visibilitychange', sync)
      }
      if (!listeners.size) {
        clearInterval(poll)
        poll = undefined
      }
    }
  }, [])
  return value
}
export async function acquireVoiceLease(scope:VoiceScope,onLost:()=>Promise<void>,purpose?:'dictation'){
 if(releasing)await releasing
 if(held||acquiring)throw Error('麦克风正在使用中，请先结束当前语音输入或会话')
 acquiring=true
 try{
 const value=await api({action:'acquire',instance_id:instance,project_id:scope.projectId,thread_id:scope.threadId,root:scope.root,expected_project_fingerprint:scope.projectFingerprint,...(purpose?{purpose}:{})})
 publish(value.lease)
 if(!value.acquired||!value.lease?.lease_token)throw Error(`另一个窗口的语音仍绑定聊天 ${value.lease?.title||value.lease?.thread_id||''}，请先明确停止旧语音`)
 held=value.lease;const acquired=held;lost=onLost
 try{await window.workbenchDesktop?.voiceLease?.({action:'register',instance_id:instance,generation:held.generation,lease_token:held.lease_token})}catch(error){if(held===acquired)await releaseVoiceLease(undefined,acquired.generation);throw error}
 if(held!==acquired)throw Error('语音开启已取消')
 timer=setInterval(()=>{if(busy||!held)return;busy=true;const lease=held;void api({...lease,action:'heartbeat'}).then(value=>{if(held===lease)publish(value.lease)}).catch(async()=>{if(held===lease){clearInterval(timer);timer=undefined;const stop=lost;await stop();if(held===lease)await releaseVoiceLease(undefined,lease.generation).catch(()=>{})}}).finally(()=>{busy=false})},2000)
 return acquired
 }finally{acquiring=false}
}
export async function releaseVoiceLease(purpose?:'voice'|'dictation',generation?:string){
 if(purpose&&held&&(held.purpose||'voice')!==purpose)return
 if(generation&&held?.generation!==generation)return
 if(releasing)return releasing
 if(!held)return
 clearInterval(timer);timer=undefined
 const lease=held
 releasing=(async()=>{try{await api({...lease,action:'release'});if(held===lease)held=undefined;await window.workbenchDesktop?.voiceLease?.({action:'unregister',instance_id:instance,generation:lease.generation});publish(undefined)}catch{publish({...lease,status:'unknown'})}finally{releasing=undefined}})()
 return releasing
}
export async function requestVoiceStop(owner:VoiceLease){const result=await window.workbenchDesktop?.voiceLease?.({action:'stop',instance_id:owner.instance_id});if(!result?.requested)throw Error('原语音窗口未响应，请先返回并停止或关闭该窗口；过期不代表麦克风已释放');await refreshVoiceLease()}
export async function resolveVoiceLease(owner:VoiceLease,note:string){await api({action:'resolve',generation:owner.generation,reviewed:true,note});if(held?.generation===owner.generation)await lost();await refreshVoiceLease()}
export function voiceLeaseGeneration(){return held?.generation}
export function ownsVoiceLease(){return Boolean(held)||acquiring}
window.workbenchDesktop?.onVoiceStop?.(value=>{if(held?.instance_id===value.instance_id&&held.generation===value.generation){const lease=held,stop=lost;void stop().then(()=>{if(held===lease)return releaseVoiceLease(undefined,lease.generation)}).catch(()=>{})}})
export async function moveVoiceLease(scope:VoiceScope){if(!held)throw Error('没有此窗口的语音所有权');const prior=held;try{const value=await api({...prior,action:'transfer',project_id:scope.projectId,thread_id:scope.threadId,root:scope.root,expected_project_fingerprint:scope.projectFingerprint,reviewed:true});if(held!==prior||!value.lease||value.lease.generation!==prior.generation||value.lease.thread_id!==scope.threadId||value.lease.project_id!==scope.projectId||value.lease.root!==scope.root||scope.projectFingerprint&&value.lease.project_fingerprint!==scope.projectFingerprint)throw Error('语音目标切换回执无效');held={...value.lease,lease_token:prior.lease_token};await window.workbenchDesktop?.voiceLease?.({action:'register',instance_id:held.instance_id,generation:held.generation,lease_token:held.lease_token});publish(held)}catch(error){if(held?.generation===prior.generation){const stop=lost;await stop();if(held?.generation===prior.generation)await releaseVoiceLease(undefined,prior.generation)}throw Error(`语音目标切换未确认，麦克风已停止；请核对主机租约：${error}`)}}
export async function persistVoiceRecovery(recovery:import('./voice-session').VoiceRecovery){if(!held)throw Error('语音所有权已释放');await api({...held,action:'recovery',recovery})}
export async function readVoiceRecovery(scope:Pick<VoiceScope,'projectId'|'threadId'>){const value=await api({action:'recovery-read',project_id:scope.projectId,thread_id:scope.threadId}) as {recovery?:import('./voice-session').VoiceRecovery};return value.recovery}
