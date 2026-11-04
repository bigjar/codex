import {useEffect,useRef,useState} from 'react'
export type DeviceView={id:string;view_id:string;policy_digest:string;project_id:string;thread_id:string;generation:string;origin:string;url:string;permissions:string[];expires_at:string}
export type DeviceItem={id:string;view_id:string;html?:string;device_approval?:{view_id:string;digest:string;permissions:string[]};network_approval?:{enabled:boolean;digest:string}}
async function request(id:string,scope:{project_id:string;thread_id:string},body:Record<string,unknown>){const r=await fetch('/api/mcp-apps/'+encodeURIComponent(id)+'/device-view',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({...scope,...body}),keepalive:body.close===true});const value=await r.json();if(!r.ok)throw Error(value.detail||'设备隔离视图不可用');return value as DeviceView}
export const deviceFeatures:Record<string,string>={camera:'camera',microphone:'microphone',geolocation:'geolocation',clipboardWrite:'clipboard-write'}
export function useMcpDeviceView(item:DeviceItem,scope:{project_id:string;thread_id:string},visible:boolean){
 const [device,setDevice]=useState<DeviceView|null>(null),[error,setError]=useState(''),[epoch,setEpoch]=useState(0),instance=useRef(crypto.randomUUID()),[documentVisible,setDocumentVisible]=useState(document.visibilityState==='visible')
 useEffect(()=>{const changed=()=>setDocumentVisible(document.visibilityState==='visible');document.addEventListener('visibilitychange',changed);return()=>document.removeEventListener('visibilitychange',changed)},[])
 const requested=Boolean(item.device_approval?.view_id===item.view_id&&item.device_approval.permissions?.length)
 useEffect(()=>{
  setDevice(null);setError('');if(!visible||!documentVisible||!requested)return
  let active=true,metadata:DeviceView|null=null,expiry:ReturnType<typeof setTimeout>|undefined
  const retire=(meta:DeviceView)=>{void window.workbenchDesktop?.unregisterMcpDeviceView?.({id:meta.id,generation:meta.generation}).catch(()=>{});void request(item.id,scope,{close:true,view_id:meta.view_id,generation:meta.generation}).catch(()=>{})}
  void(async()=>{
   const meta=await request(item.id,scope,{view_id:item.view_id,policy_digest:item.device_approval!.digest,instance:instance.current});metadata=meta
   const url=new URL(meta.url),origin=new URL(meta.origin);if(origin.protocol!=='http:'||origin.hostname!==`nexus-mcp-${meta.generation}.localhost`||!origin.port||url.origin!==meta.origin||url.pathname.indexOf('/view/')!==0||url.search||url.hash||meta.view_id!==item.view_id||meta.id!==item.id||meta.project_id!==scope.project_id||meta.thread_id!==scope.thread_id||meta.policy_digest!==item.device_approval!.digest||!meta.permissions.length||meta.permissions.some(p=>!deviceFeatures[p]))throw Error('设备视图身份无效')
   if(!active){retire(meta);return}
   if(window.workbenchDesktop){if(!window.workbenchDesktop.registerMcpDeviceView)throw Error('当前桌面版本不支持设备隔离视图');const registered=await window.workbenchDesktop.registerMcpDeviceView({id:meta.id,projectId:meta.project_id,threadId:meta.thread_id,viewId:meta.view_id,policyDigest:meta.policy_digest,generation:meta.generation});if(registered.origin!==meta.origin||registered.generation!==meta.generation)throw Error('桌面设备登记身份不符')}
   if(!active){retire(meta);return}
   setDevice(meta);expiry=setTimeout(()=>{setDevice(null);setError('设备视图已到期，点击重新开启后继续。');retire(meta)},Math.max(0,Math.min(300_000,Date.parse(meta.expires_at)-Date.now())))
  })().catch(error=>{if(metadata)retire(metadata);if(active)setError(String(error))})
  return()=>{active=false;clearTimeout(expiry);if(metadata)retire(metadata)}
 },[item.id,item.view_id,item.html,item.device_approval?.digest,JSON.stringify(item.device_approval?.permissions),item.network_approval?.enabled,item.network_approval?.digest,scope.project_id,scope.thread_id,visible,documentVisible,requested,epoch])
 return {device,error,requested,active:visible&&documentVisible,restart:()=>setEpoch(value=>value+1)}
}
