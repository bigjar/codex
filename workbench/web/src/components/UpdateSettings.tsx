import {useEffect,useState} from 'react'
type State={phase:string;available:boolean;feed?:string;name?:string;message?:string}
export function UpdateSettings(){
 const api=window.workbenchDesktop?.updates
 const [state,setState]=useState<State>(),[feed,setFeed]=useState(''),[busy,setBusy]=useState(false),[error,setError]=useState('')
 useEffect(()=>{if(!api)return;let live=true;const poll=()=>void api().then(v=>{if(live){setState(v);setFeed(f=>f||v.feed||'')}}).catch(e=>{if(live)setError(String(e))});poll();const t=setInterval(poll,3000);return()=>{live=false;clearInterval(t)}},[api])
 if(!api)return null
 async function act(action:string){setBusy(true);setError('');try{setState(await api!({action,...(action==='configure'?{feed}:{})}))}catch(e){setError(String(e))}finally{setBusy(false)}}
 return <section className="settings-section"><h2>应用更新</h2><label>HTTPS更新源<input aria-label="应用更新源" value={feed} onChange={e=>setFeed(e.target.value)} placeholder="https://updates.example/releases.json"/></label><button disabled={busy} onClick={()=>void act('configure')}>保存更新源</button><p>{state?.available?'使用系统更新器下载并验证已签名安装包':'自动更新需要正式Developer ID签名安装版；当前可使用校验后的安装包。'}</p><button disabled={busy||!state?.available||!state.feed||['checking','downloading'].includes(state.phase)} onClick={()=>void act('check')}>检查并下载更新</button>{state?.phase==='ready'?<button disabled={busy} onClick={()=>void act('install')}>保存草稿并重启安装 {state.name}</button>:null}<p role="status">{state?.message||state?.phase}</p>{error?<p role="alert">{error}</p>:null}</section>
}
