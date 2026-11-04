import {useEffect,useRef,useState} from 'react'
import './LocalServices.css'

type Status={state:string;tab?:{title:string;url:string};expires_at?:string}
export function BrowserExtensionConnection({threadId,workspaceId,disabled,onOperation,onAttached}:{threadId:string;workspaceId:string;disabled:boolean;onOperation:(action:string)=>Promise<{result:Status&{pairing_url?:string}}>;onAttached:()=>void}){
 const [pairing,setPairing]=useState(''),[status,setStatus]=useState<Status>({state:'disconnected'}),[error,setError]=useState('')
 const epoch=useRef(0)
 useEffect(()=>{epoch.current++;setPairing('');setStatus({state:'disconnected'});return()=>{epoch.current++}},[threadId,workspaceId])
 useEffect(()=>{
  if(!pairing||disabled)return
  let disposed=false,timer:ReturnType<typeof setTimeout>;const controller=new AbortController()
  const poll=async()=>{try{const response=await fetch(`/api/browser/${encodeURIComponent(threadId)}/external`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({workspace_id:workspaceId,action:'extension_status'}),signal:controller.signal});const value=await response.json();if(!response.ok||value.ok===false)throw Error(value.detail||value.error||'扩展连接状态不可用');if(!disposed){setStatus(value.result);if(value.result.state==='disconnected')setPairing('')}}catch(caught){if(!disposed)setError(String(caught))}finally{if(!disposed)timer=setTimeout(poll,1000)}}
  void poll();return()=>{disposed=true;clearTimeout(timer);controller.abort()}
 },[pairing,disabled,threadId,workspaceId])
 const act=async(action:string)=>{const expected=epoch.current;setError('');try{const value=await onOperation(action);if(epoch.current!==expected)return;if(action==='extension_pair'){setPairing(value.result.pairing_url||'');setStatus(value.result)}else if(action==='extension_attach'){setPairing('');onAttached()}else{setPairing('');setStatus({state:'disconnected'})}}catch(caught){if(epoch.current===expected)setError(String(caught))}}
 return <section aria-label="浏览器扩展连接"><h4>使用浏览器扩展</h4><p>在 Chromium、Chrome 或 Edge 的扩展管理页开启开发者模式，解压后选择“加载已解压的扩展程序”。扩展需要调试权限；连接仅授权你选中的网页，原浏览器保留登录状态和下载。</p><a href="/browser-extension.zip" download="NEXUS-browser-extension.zip">下载本地扩展</a><p>点击生成地址，在所选网页的扩展弹窗中粘贴并分享标签，然后回到这里确认。配对五分钟内有效，连接一小时后需重新授权。</p><button disabled={disabled} onClick={()=>void act('extension_pair')}>生成扩展配对地址</button>{pairing?<><label>一次性扩展配对地址<input aria-label="一次性扩展配对地址" value={pairing} readOnly onFocus={event=>event.currentTarget.select()}/></label><p role="status">{status.state==='selected'?'扩展已选择标签，请核对后连接':'等待你在扩展中选择标签'}</p>{status.tab?<article><strong>{status.tab.title||'网页'}</strong><p>{status.tab.url}</p><button disabled={disabled||status.state!=='selected'} onClick={()=>void act('extension_attach')}>确认连接所选标签</button></article>:null}<button disabled={disabled} onClick={()=>void act('extension_cancel')}>取消配对</button></>:null}{error?<p role="alert">{error}</p>:null}</section>
}
