import {useEffect,useRef,useState} from 'react'
import {devApi,devBody,type DevScope} from '../lib/developer'

type Entry={path:string;root:string;revision:string;source_version:string;updated_at:string;dirty:true}
type Listing={root:string;drafts:Entry[]}
export function ArtifactDraftRecovery({scope,visible,onOpen,activePath,activeDirty=false,compact=false}:{scope:DevScope;visible:boolean;onOpen:(path:string)=>Promise<void>|void;activePath?:string|null;activeDirty?:boolean;compact?:boolean}){
 const owner=JSON.stringify([scope.projectId,scope.threadId]),current=useRef(owner);current.current=owner
 const [listing,setListing]=useState<Listing|null>(null),[listingOwner,setListingOwner]=useState(owner),[busy,setBusy]=useState(false),[error,setError]=useState(''),[loadError,setLoadError]=useState(''),[notice,setNotice]=useState('')
 const alive=useRef(true),epoch=useRef(0),belongs=()=>alive.current&&current.current===owner
 useEffect(()=>{alive.current=true;return()=>{alive.current=false}},[])
 async function refresh(){const request=++epoch.current;try{const value=await devApi(scope,'drafts/artifact',undefined,{include_prior_roots:'1'});if(!belongs()||request!==epoch.current)return;if(typeof value.root!=='string'||!Array.isArray(value.drafts)||value.drafts.some((d:Entry)=>typeof d.path!=='string'||typeof d.root!=='string'||typeof d.revision!=='string'||typeof d.source_version!=='string'||d.dirty!==true))throw Error('产物草稿列表响应无效');setListing(value);setListingOwner(owner);setLoadError('')}catch(error){if(belongs()&&request===epoch.current)setLoadError(String(error))}}
 useEffect(()=>{setListing(null);setListingOwner(owner);setError('');setLoadError('');setNotice('');setBusy(false);if(!visible)return;let timer:ReturnType<typeof setTimeout>|undefined,active=true;const poll=async()=>{await refresh();if(active)timer=setTimeout(()=>void poll(),2500)};void poll();return()=>{active=false;epoch.current++;clearTimeout(timer)}},[owner,visible])
 const value=listingOwner===owner?listing:null
 async function snapshot(entry:Entry){if(!value)throw Error('草稿列表尚未就绪');const result=await devApi(scope,'drafts/artifact/file',undefined,{path:entry.path,draft_root:entry.root});if(result.current_root!==value.root||result.root!==entry.root||result.path!==entry.path||result.revision!==entry.revision||result.dirty!==true||!result.data)throw Error('草稿目录、版本或内容已变化，请刷新后重新核对');return result}
 function download(entry:Entry,result:any){const file=new Blob([JSON.stringify({path:entry.path,root:result.root,data:result.data},null,2)],{type:'application/json'}),url=URL.createObjectURL(file),a=document.createElement('a');a.href=url;a.download=(entry.path.split('/').at(-1)||'artifact')+'.draft.json';a.click();setTimeout(()=>URL.revokeObjectURL(url),1000)}
 async function act(entry:Entry,action:'open'|'export'|'discard'){
  if(busy||!value)return;if(action==='discard'&&!window.confirm(`明确丢弃 ${entry.path} 的个人产物草稿？只删除这个版本的草稿，不写源文件。`))return
  const root=value.root;setBusy(true);setError('');setNotice('')
  try{
   if(action==='discard'){
    const result=await devApi(scope,'drafts/artifact/file',{...devBody(scope,{path:entry.path,root:entry.root,draft_root:entry.root,current_root:root,revision:entry.revision,reviewed:true}),method:'DELETE'});if(result.current_root!==root||result.root!==entry.root||result.path!==entry.path||result.data!==null||result.dirty!==false)throw Error('草稿丢弃回执无效，请刷新核对');if(belongs())setNotice(`已丢弃 ${entry.path} 的个人草稿，源文件未改动`)
   }else{const result=await snapshot(entry);if(!belongs())return;if(action==='open'){if(result.source_unavailable)throw Error('源文件不存在或授权已撤销。可下载私有草稿或明确丢弃；不会自动创建源文件。');await onOpen(entry.path)}else{download(entry,result);setNotice(result.source_unavailable?'已下载私有草稿；未读取已不可访问的源文件':'已下载个人草稿副本')}}
  }catch(error){if(belongs())setError(String(error))}finally{if(belongs()){setBusy(false);await refresh()}}
 }
 if(compact&&!value?.drafts.length&&!loadError&&!error&&!notice)return null
 return <section className="artifact-draft-recovery" aria-label="个人产物草稿恢复"><details open={Boolean(value?.drafts.length)||undefined}><summary>个人产物草稿 {value?.drafts.length??''}</summary><button type="button" disabled={busy} onClick={()=>{setError('');void refresh()}}>刷新产物草稿</button>{value?.drafts.map(entry=><div className="artifact-draft-recovery-row" key={entry.root+'\0'+entry.path}><code>{entry.path}</code><small>{entry.root!==value.root?'旧目录私有快照 · ':''}{entry.root}</small><small>{entry.source_version.slice(0,12)} · {entry.updated_at}</small><button type="button" disabled={busy||entry.root!==value.root} aria-label={`继续编辑草稿 ${entry.path}`} onClick={()=>void act(entry,'open')}>继续编辑／核对</button><button type="button" disabled={busy} aria-label={`下载草稿 ${entry.path}`} onClick={()=>void act(entry,'export')}>下载私有草稿</button><button type="button" disabled={busy||activePath===entry.path&&entry.root===value.root} aria-label={`丢弃草稿 ${entry.path}`} onClick={()=>void act(entry,'discard')}>明确丢弃草稿</button>{activePath===entry.path&&entry.root===value.root?<small>{activeDirty?'当前文件有草稿，请在编辑器内保存或丢弃。':'当前文件已打开，请在编辑器内核对草稿。'}</small>:null}</div>)}{value&&!value.drafts.length?<small>没有未保存的个人产物草稿。</small>:null}</details>{loadError?<p role="alert">{loadError}</p>:null}{error?<p role="alert">{error}</p>:null}{notice?<p role="status">{notice}</p>:null}</section>
}
