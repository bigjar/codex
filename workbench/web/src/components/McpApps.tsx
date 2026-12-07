import {useEffect,useMemo,useRef,useState} from 'react'
import { subscribeSharedGlobalEvents } from '../lib/global-events'
import './McpApps.css'
import {version as workbenchVersion} from '../../package.json'
import {useMcpDeviceView,deviceFeatures} from './McpDeviceView'
type Action={id:string;run_id:string;status:string;result?:{result?:unknown};fingerprint?:string}
type App={policy_digest?:string;device_permissions?:string[];device_approval?:{view_id:string;digest:string;permissions:string[]};network_policy?:Record<string,string[]>;network_approval?:{enabled:boolean;digest:string;view_id:string};id:string;name:string;uri:string;view_id:string;status:string;html?:string;error?:string;source_tool:string;arguments:Record<string,unknown>;result:unknown;last_result?:unknown;context?:{params:unknown};actions:Action[]}
async function api(path:string,scope:{project_id:string;thread_id:string},body?:Record<string,unknown>){const r=await fetch('/api/mcp-apps'+path+(body?'':'?'+new URLSearchParams(scope)),body?{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({...scope,...body})}:{});const value=await r.json();if(!r.ok)throw Error(value.detail||'App请求失败');return value}
function View({item,scope,onRun,visible}:{item:App;scope:{project_id:string;thread_id:string};onRun:(rid:string)=>void;visible:boolean}){
 const visibleRef=useRef(visible);visibleRef.current=visible
 const frame=useRef<HTMLIFrameElement>(null),token=useRef(crypto.randomUUID()),current=useRef(item),onRunRef=useRef(onRun);current.current=item;onRunRef.current=onRun
 const networkEnabled=item.network_approval?.enabled===true&&item.network_approval.view_id===item.view_id
 const devices=useMcpDeviceView(item,scope,visible)
 const source=useMemo(()=>devices.requested?(devices.device?.url||'about:blank'):networkEnabled?'/api/mcp-apps/'+encodeURIComponent(item.id)+'/proxy?'+new URLSearchParams({...scope,view_id:item.view_id,generation:crypto.randomUUID()}):'/mcp-app-proxy.html?view='+crypto.randomUUID(),[item.html,item.view_id,networkEnabled,item.network_approval?.digest,devices.requested,devices.device?.url])
 const[error,setError]=useState(''),[ready,setReady]=useState(false),sent=useRef('')
 const[link,setLink]=useState<{url:string;accept:()=>void;reject:()=>void}|null>(null),pendingLink=useRef(false)
 useEffect(()=>{const value=JSON.stringify(item.last_result||item.result);if(visible&&ready&&value!==sent.current){sent.current=value;frame.current?.contentWindow?.postMessage({token:token.current,payload:{jsonrpc:'2.0',method:'ui/notifications/tool-result',params:item.last_result||item.result}},'*')}},[visible,ready,item.last_result,item.result])
 useEffect(()=>{
  let active=true,initialized=false,negotiated=false;setReady(false)
  const send=(payload:unknown)=>frame.current?.contentWindow?.postMessage({token:token.current,payload},'*')
  const receive=async(e:MessageEvent)=>{
   if(e.source!==frame.current?.contentWindow)return
   if(e.data?.type==='nexus-mcp-app-proxy-ready'){frame.current?.contentWindow?.postMessage({type:'nexus-mcp-app-init',token:token.current,html:current.current.html},'*');return}
   if(e.data?.token!==token.current)return
   const m=e.data.payload
   try{
    if(!m||m.jsonrpc!=='2.0'||typeof m.method!=='string'||JSON.stringify(m).length>64000)return
    const respond=(result:unknown)=>{if(active&&m.id!==undefined)send({jsonrpc:'2.0',id:m.id,result})}
    if(m.method==='ui/initialize'){
     if(negotiated)throw Error('重复初始化');if(m.params?.protocolVersion!=='2026-01-26')throw Error('不支持的MCP Apps协议');negotiated=true
     respond({protocolVersion:'2026-01-26',hostInfo:{name:'NEXUS Workbench',version:workbenchVersion},hostCapabilities:{openLinks:{},serverTools:{},serverResources:{},sandbox:{permissions:Object.fromEntries((devices.device?.permissions||[]).map(p=>[p,{}])),csp:networkEnabled?item.network_policy||{}:{}}},hostContext:{theme:'dark',displayMode:'inline',locale:navigator.language}});return
    }
    if(m.method==='ui/notifications/initialized'){
     if(!negotiated||initialized)return;initialized=true;sent.current=JSON.stringify(current.current.last_result||current.current.result);setReady(true);send({jsonrpc:'2.0',method:'ui/notifications/tool-input',params:{arguments:current.current.arguments}});send({jsonrpc:'2.0',method:'ui/notifications/tool-result',params:current.current.last_result||current.current.result});return
    }
    if(!initialized)throw Error('App尚未完成初始化')
    if(!visibleRef.current&&['tools/call','ui/message','ui/update-model-context','ui/open-link'].includes(m.method))throw Error('App当前内容区不可见，新操作已拒绝；请先显示此区域')
    if(m.method==='ping'){respond({});return}
    if(m.method==='ui/open-link'){
     if(pendingLink.current)throw Error('已有待审核外链');if(typeof m.params?.url!=='string'||m.params.url.length>2000||/[\u0000-\u0020]/.test(m.params.url))throw Error('外链格式无效');const url=new URL(m.params.url);if(!['http:','https:'].includes(url.protocol)||url.username||url.password)throw Error('仅支持无凭据的HTTP(S)外链');pendingLink.current=true;setLink({url:url.href,accept:()=>{respond({});pendingLink.current=false;setLink(null)},reject:()=>{if(active)send({jsonrpc:'2.0',id:m.id,error:{code:-32000,message:'Link opening denied by user'}});pendingLink.current=false;setLink(null)}});return
    }
    if(m.method==='resources/read'){if(m.params?.uri!==item.uri)throw Error('只能读取当前App资源');respond({contents:[{uri:item.uri,mimeType:'text/html;profile=mcp-app',text:item.html}]});return}
    if(['tools/call','ui/message','ui/update-model-context'].includes(m.method)){
     setError('')
     if(!['string','number'].includes(typeof m.id))throw Error('App请求缺少有效ID')
     const toolCall=m.method==='tools/call'
     let receipt:Action=await api(`/${encodeURIComponent(item.id)}/${toolCall?'call':'context'}`,scope,{request_id:token.current+':'+JSON.stringify(m.id),...(toolCall?{name:m.params?.name,arguments:m.params?.arguments||{}}:{method:m.method,params:m.params})})
     if(!active)return
     if(receipt.status==='running')onRunRef.current(receipt.run_id)
     while(active&&receipt.status==='running'){await new Promise(resolve=>setTimeout(resolve,300));if(!active)return;const data=await api('',scope);const app=data.apps.find((a:App)=>a.id===item.id);receipt=app?.actions.find((a:Action)=>a.id===receipt.id)||receipt}
     if(!active)return
     if(receipt.status!=='completed')throw Error(receipt.status==='unknown'?'操作结果未知，请核对远端结果':'操作已取消、超时或失败')
     respond(receipt.result?.result||{});return
    }
    if(['notifications/message','ui/notifications/size-changed'].includes(m.method))return
    if(m.id!==undefined)send({jsonrpc:'2.0',id:m.id,error:{code:-32601,message:'此App桥接方法尚不支持'}})
   }catch(error){if(active){setError(String(error));if(m?.id!==undefined)send({jsonrpc:'2.0',id:m.id,error:{code:-32000,message:String(error)}})}}
  }
  window.addEventListener('message',receive)
  const timeout=setTimeout(()=>{if(active&&!initialized)setError('App初始化超时，可重新加载资源')},10000)
  return()=>{active=false;pendingLink.current=false;setLink(null);send({jsonrpc:'2.0',id:'teardown',method:'ui/resource-teardown',params:{}});clearTimeout(timeout);window.removeEventListener('message',receive)}
 },[source,item.id,scope.project_id,scope.thread_id])
 return <div className="mcp-app-view">{link?<div className="mcp-app-link-review" role="region" aria-label="App外链审核"><p>插件请求打开外部网页：</p><a href={link.url} target="_blank" rel="noopener noreferrer" onClick={link.accept}>{link.url}</a><button onClick={link.reject}>拒绝打开</button></div>:null}{!ready?<small>等待 App 初始化…</small>:null}{error?<p role="alert">{error}</p>:null}{devices.requested&&(!devices.active||!devices.device)?<p>{devices.error||'设备视图已暂停或正在建立隔离来源。'}{visible&&devices.error?<button onClick={devices.restart}>重新开启设备视图</button>:null}</p>:<iframe ref={frame} title="MCP App隔离视图" sandbox={devices.device?'allow-scripts allow-same-origin':'allow-scripts'} allow={devices.device?devices.device.permissions.map(p=>deviceFeatures[p]+' '+devices.device!.origin).join('; '):undefined} referrerPolicy="no-referrer" src={source}/>}</div>
}
export function McpAppsPanel({projectId,threadId,onRun,visible=true}:{projectId:string;threadId:string|null;onRun:(rid:string)=>void;visible?:boolean}){
 const visibleRef=useRef(visible);visibleRef.current=visible
 const selectionKey='mcp-app-selected:'+JSON.stringify([projectId,threadId])
 const[items,setItems]=useState<App[]>([]),[selected,setSelected]=useState(()=>sessionStorage.getItem(selectionKey)||''),[error,setError]=useState(''),[busy,setBusy]=useState(false)
 const latest=useRef(''),adopted=useRef(new Set<string>()),runCallback=useRef(onRun);runCallback.current=onRun
 const scope={project_id:projectId,thread_id:threadId||''},generation=useRef(0)
 const refresh=async()=>{if(!threadId||!visibleRef.current)return;const owner=generation.current;const result=await api('',scope);if(owner!==generation.current||!visibleRef.current)return;const previous=latest.current;latest.current=result.apps[0]?.id||'';setItems(result.apps);setSelected(id=>result.apps.some((a:App)=>a.id===id)&&(!previous||id!==previous||previous===latest.current)?id:latest.current)}
 useEffect(()=>{generation.current++;setItems([]);setError('');latest.current='';adopted.current.clear()},[projectId,threadId])
 useEffect(()=>{if(!threadId||!visible)return;let live=true;const reload=()=>void refresh().catch(e=>{if(live)setError(String(e))});reload();const unsubscribe=subscribeSharedGlobalEvents({onEvent(event){if(event.kind==='runs_changed'||event.kind==='attention_changed'||event.kind==='integrations_changed'||event.kind==='resync_required')reload()}});const timer=setInterval(reload,5000);return()=>{live=false;generation.current++;unsubscribe();clearInterval(timer)}},[projectId,threadId,visible])
 useEffect(()=>{if(selected)sessionStorage.setItem(selectionKey,selected)},[selected,selectionKey])
 const item=items.find(i=>i.id===selected)
 const [deviceChoices,setDeviceChoices]=useState<string[]>([]),[deviceReviewed,setDeviceReviewed]=useState(false),[devicePaused,setDevicePaused]=useState(false)
 useEffect(()=>{setDeviceChoices(item?.device_approval?.permissions||[]);setDeviceReviewed(false);setDevicePaused(false)},[item?.id,item?.view_id])
 async function devicePermissions(selected:string[]){if(!item||!visibleRef.current)return;setDevicePaused(true);setBusy(true);setError('');try{const review=await api('/'+encodeURIComponent(item.id)+'/network-policy',scope);if(review.view_id!==item.view_id||review.policy_digest!==item.policy_digest)throw Error('App内容或声明已变化，请重新查看后审核');await api('/'+encodeURIComponent(item.id)+'/device-permissions',scope,{view_id:review.view_id,policy_digest:review.policy_digest,permissions:selected,reviewed:deviceReviewed});await refresh();setDeviceChoices(selected);setDeviceReviewed(false);setDevicePaused(false)}catch(error){setError(String(error))}finally{setBusy(false)}}
 async function network(allowed:boolean){if(!item||!visibleRef.current)return;setDevicePaused(true);setBusy(true);setError('');try{const review=await api('/'+encodeURIComponent(item.id)+'/network-policy',scope);if(review.view_id!==item.view_id||review.policy_digest!==item.policy_digest)throw Error('App内容或声明已变化，请重新查看后审核');await api('/'+encodeURIComponent(item.id)+'/network-policy',scope,{...review,enabled:allowed,reviewed:allowed});await refresh();setDevicePaused(false)}catch(e){setError(String(e))}finally{setBusy(false)}}
 const observeRun=(rid:string)=>{if(!adopted.current.has(rid)){adopted.current.add(rid);runCallback.current(rid)}}
 useEffect(()=>{for(const app of items)for(const action of app.actions)if(action.status==='running')observeRun(action.run_id)},[items])
 async function act(action:string,body:Record<string,unknown>={}){if(!item||!visibleRef.current)return;if(action==='reload')setDevicePaused(true);setBusy(true);setError('');try{await api(`/${encodeURIComponent(item.id)}/${action}`,scope,body);await refresh();if(action==='reload')setDevicePaused(false)}catch(e){setError(String(e))}finally{setBusy(false)}}
 return <section className="mcp-apps-panel" aria-label="插件 App"><header><strong>插件 App</strong><select aria-label="选择插件 App" value={selected} onChange={e=>setSelected(e.target.value)}><option value="">选择视图</option>{items.map(i=><option key={i.id} value={i.id}>{i.name} · {i.source_tool}</option>)}</select>{item?<><button disabled={busy||item.status==='loading'||item.status==='revoked'} onClick={()=>void act('reload')}>重新加载资源</button>{item.status==='loading'?<button onClick={()=>void act('cancel-load')}>取消加载</button>:null}</>:null}</header>{error?<p role="alert">{error}</p>:null}{!item?<p>调用带有互动界面的 MCP 工具后，视图会显示在这里。</p>:<><small>{item.name} · {item.status==='ready'?'资源已就绪':item.status} · {item.uri}</small>{item.network_policy&&Object.values(item.network_policy).some(origins=>origins.length)?<section aria-label="App网络域名审核"><strong>App声明的网络与资源范围</strong>{Object.entries(item.network_policy).map(([kind,origins])=>origins.length?<p key={kind}>{kind}: {origins.join('、')}</p>:null)}<small>仅为此视图启用所列origin；插件保持隔离，无宿主凭据；设备权限单独审核。重新加载资源后需重新审核。</small><button disabled={busy||item.status!=='ready'} onClick={()=>void network(item.network_approval?.enabled!==true)}>{item.network_approval?.enabled?'撤销网络权限':'审核并允许所列域名'}</button></section>:null}{item.device_permissions?.length?<section aria-label="App设备权限审核"><strong>设备能力</strong><small>当前授权：{item.device_approval?.view_id===item.view_id&&item.device_approval.permissions.length?item.device_approval.permissions.join('、'):'无'}</small><p>所选能力仅用于当前内容和聊天的独立隔离来源，浏览器和操作系统仍会核对权限。隐藏或切换会结束捕获并重建设备视图，请先提交插件内的编辑。</p>{item.device_permissions.map(name=><label key={name}><input type="checkbox" checked={deviceChoices.includes(name)} disabled={busy} onChange={event=>{setDeviceChoices(values=>event.target.checked?[...values,name]:values.filter(v=>v!==name));setDeviceReviewed(false)}}/>{({camera:'摄像头',microphone:'麦克风',geolocation:'位置',clipboardWrite:'写入剪贴板'} as Record<string,string>)[name]||name}</label>)}<label><input type="checkbox" checked={deviceReviewed} onChange={event=>setDeviceReviewed(event.target.checked)}/>已核对以上设备能力及插件用途</label><button disabled={busy||!deviceReviewed||item.status!=='ready'} onClick={()=>void devicePermissions(deviceChoices)}>允许所选设备能力</button><button disabled={busy} onClick={()=>void devicePermissions([])}>撤销设备权限</button>{devicePaused?<p>设备视图已暂停；重新审核权限或加载资源后再开启。</p>:null}</section>:null}{item.context?<details><summary>已保存 App 上下文</summary><pre>{JSON.stringify(item.context.params,null,2)}</pre></details>:null}{item.error?<p role="alert">{item.error}</p>:null}{item.actions.filter(a=>['running','unknown','interrupted','failed'].includes(a.status)).map(a=><div className="mcp-app-action" key={a.id}><span>{a.status==='unknown'?'远端结果未知，后续操作已暂停':a.status==='running'?'App操作进行中':a.status==='interrupted'?'App操作已中断':'App操作失败'}</span>{a.status==='running'?<button onClick={()=>void fetch(`/api/runs/${encodeURIComponent(a.run_id)}/cancel`,{method:'POST'}).then(refresh).catch(e=>setError(String(e)))}>取消 App 操作</button>:null}{a.status==='unknown'?<button onClick={()=>{if(window.confirm('核对远端结果后解除暂停；原操作不会重放。继续？'))void act('resolve',{action_id:a.id,reviewed:true})}}>已核对远端结果</button>:null}</div>)}{!devicePaused&&item.status==='ready'&&item.html?<View key={item.id+item.view_id} visible={visible} item={item} scope={scope} onRun={observeRun}/>:null}</> }</section>
}
