import {useEffect,useState} from 'react'
async function request(route:string,method='GET',body?:unknown,signal?:AbortSignal){const r=await fetch('/api/composer-predictions'+route,{method,headers:{'content-type':'application/json'},body:body?JSON.stringify(body):undefined,signal});const v=await r.json();if(!r.ok)throw Error(v.detail||'预测请求失败');return v}
const EVENT='nexus:predictions-changed'
export function ComposerPredictionSettings(){const [enabled,setEnabled]=useState(false),[busy,setBusy]=useState(false),[error,setError]=useState('');useEffect(()=>{let alive=true;void request('').then(v=>{if(alive)setEnabled(v.settings.enabled===true)}).catch(e=>{if(alive)setError(String(e))});return()=>{alive=false}},[])
 return <section className="settings-section"><header className="settings-section-header"><h2>输入预测</h2></header><p>使用现有模型生成跟进草稿，可能产生费用。按 Tab 将建议填入输入框。</p><label><input type="checkbox" aria-label="显示输入预测" checked={enabled} disabled={busy} onChange={e=>{const value=e.target.checked;setBusy(true);setError('');void request('','PUT',{enabled:value,reviewed:true}).then(()=>{setEnabled(value);window.dispatchEvent(new Event(EVENT))}).catch(e=>setError(String(e))).finally(()=>setBusy(false))}}/>显示输入预测</label>{error?<p role="alert">{error}</p>:null}</section>
}
export function useComposerPrediction({projectId,threadId,sourceRunId,running}:{
 projectId:string
 threadId:string|null
 sourceRunId?:string
 running:boolean
}){
 const [enabled,setEnabled]=useState(false)
 const [prediction,setPrediction]=useState<{key:string;text:string}>()
 const [dismissed,setDismissed]=useState<string>()
 const key=threadId&&sourceRunId?JSON.stringify([projectId,threadId,sourceRunId]):undefined

 useEffect(()=>{
  const controller=new AbortController()
  const refresh=()=>void request('',undefined,undefined,controller.signal).then(result=>{
   if(!controller.signal.aborted)setEnabled(result.settings.enabled===true)
  }).catch(()=>{})
  refresh()
  window.addEventListener(EVENT,refresh)
  return()=>{controller.abort();window.removeEventListener(EVENT,refresh)}
 },[])

 useEffect(()=>{
  if(!enabled||running||!key||!threadId||!sourceRunId||dismissed===key||prediction?.key===key)return
  const controller=new AbortController()
  const scope={project_id:projectId,thread_id:threadId}
  const route='/'+crypto.randomUUID()
  let pending=true
  const generate=async()=>{
   let result=await request(route,'POST',{...scope,source_run_id:sourceRunId},controller.signal)
   for(let attempt=0;result.status==='running'&&attempt<60;attempt++){
    await new Promise(resolve=>setTimeout(resolve,250))
    if(controller.signal.aborted)return
    result=await request(route+'?'+new URLSearchParams(scope),undefined,undefined,controller.signal)
   }
   pending=result.status==='running'
   if(!controller.signal.aborted&&result.status==='completed'&&result.source_run_id===sourceRunId){
    setPrediction({key,text:result.draft??''})
   }
  }
  void generate().catch(()=>{})
  return()=>{
   controller.abort()
   if(pending)void request(route+'/cancel','POST',scope).catch(()=>{})
  }
 },[enabled,running,key,projectId,threadId,sourceRunId,dismissed,prediction?.key])

 return {
  text:enabled&&!running&&key&&prediction?.key===key&&dismissed!==key?prediction.text:'',
  dismiss:()=>{if(key)setDismissed(key)},
 }
}
