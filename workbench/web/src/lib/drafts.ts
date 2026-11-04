import { useCallback, useEffect, useRef, useState } from 'react'
import { devApi, devBody, type DevScope } from './developer'
const flushers=new Map<string,()=>Promise<void>>()
const retiring=new Set<()=>Promise<void>>()
export function registerDraftFlusher(key:string,flush:()=>Promise<void>){flushers.set(key,flush);return()=>{if(flushers.get(key)===flush)flushers.delete(key)}}
export async function flushDrafts(){await Promise.all([...new Set([...flushers.values(),...retiring])].map(flush=>flush()))}
export function useDurableDraft<T>(scope:DevScope,kind:'editor'|'composer',initial:()=>T){
 const key=`durable-draft:${scope.projectId}:${scope.threadId||''}:${kind}`
 const cache=()=>{try{return JSON.parse(sessionStorage.getItem(key)||'null')}catch{return null}}
 const pending=useRef(cache())
 const [value,render]=useState<T>(()=>pending.current?.data??initial()),[loading,setLoading]=useState(true),[status,setStatus]=useState('正在读取草稿…')
 const current=useRef(value),revision=useRef<string|null>(null),root=useRef(''),dirty=useRef(false),ready=useRef(false),alive=useRef(true),flight=useRef<Promise<void>|null>(null),timer=useRef<ReturnType<typeof setTimeout>|undefined>(undefined)
 const writeCache=()=>{try{sessionStorage.setItem(key,JSON.stringify({data:current.current,revision:revision.current,root:root.current}))}catch{if(alive.current)setStatus('本地缓存已满，请等待草稿落盘')}}
 const flush=useCallback(async()=>{
  clearTimeout(timer.current)
  if(flight.current){await flight.current;}
  if(!dirty.current)return
  if(!ready.current)throw Error('草稿存储尚未连接，内容保留在当前窗口')
  const save=async()=>{
   while(dirty.current){
    const snapshot=current.current
    if(alive.current)setStatus('正在保存草稿…')
    try{
     const result=await devApi(scope,`drafts/${kind}`,{...devBody(scope,{root:root.current,revision:revision.current,data:snapshot}),method:'PUT'})
     revision.current=result.revision
     if(current.current===snapshot){dirty.current=false;sessionStorage.removeItem(key)}else writeCache()
     if(alive.current)setStatus(dirty.current?'正在保存草稿…':'草稿已保存')
    }catch(error){writeCache();if(alive.current)setStatus(`草稿未落盘：${error}`);throw error}
   }
  }
  const promise=save();flight.current=promise
  try{await promise}finally{if(flight.current===promise)flight.current=null}
 // The hook is scoped by the parent's React key; refs hold pending edits across awaits.
 // eslint-disable-next-line react-hooks/exhaustive-deps
 },[key])
 const setValue=useCallback((update:T|((previous:T)=>T))=>{
  const next=typeof update==='function'?(update as (previous:T)=>T)(current.current):update
  current.current=next;dirty.current=true;render(next);writeCache();setStatus('正在保存草稿…');clearTimeout(timer.current);timer.current=setTimeout(()=>void flush().catch(()=>{}),250)
 // eslint-disable-next-line react-hooks/exhaustive-deps
 },[flush])
 useEffect(()=>{
  alive.current=true;let abandoned=false;let retry:ReturnType<typeof setTimeout>|undefined
  const load=async()=>{try{
   const result=await devApi(scope,`drafts/${kind}`)
   if(abandoned)return
   if(typeof result.root!=='string')throw Error('草稿存储响应无效')
   root.current=result.root;revision.current=result.revision;ready.current=true
   if(pending.current||dirty.current){
    if(pending.current?.root&&pending.current.root!==result.root)throw Error('目录已变化，本地草稿保留，请核对')
    if(pending.current?.revision!==result.revision&&result.data!=null&&JSON.stringify(current.current)!==JSON.stringify(result.data)){ready.current=false;throw Error('草稿版本冲突，本地内容保留，请核对其他窗口')}
    dirty.current=true
   }else if(result.data!=null){current.current=result.data;render(result.data)}
   setLoading(false);setStatus('草稿已保存');if(dirty.current)void flush().catch(()=>{})
  }catch(error){if(!abandoned){setLoading(false);setStatus(`草稿未连接：${error}`);retry=setTimeout(()=>void load(),2000)}}}
  void load();flushers.set(key,flush)
  return()=>{abandoned=true;alive.current=false;clearTimeout(timer.current);clearTimeout(retry);if(dirty.current||flight.current){retiring.add(flush);void flush().then(()=>retiring.delete(flush)).catch(()=>{})}if(flushers.get(key)===flush)flushers.delete(key)}
 // eslint-disable-next-line react-hooks/exhaustive-deps
 },[key,flush])
 const reload=async()=>{if(!window.confirm('重新读取会替换当前草稿；请先复制需要保留的内容。继续？'))return;const result=await devApi(scope,`drafts/${kind}`);pending.current=null;ready.current=true;root.current=result.root;revision.current=result.revision;dirty.current=false;current.current=result.data??initial();render(current.current);sessionStorage.removeItem(key);setStatus('草稿已保存')}
 return {value,setValue,loading,status,flush,reload}
}
