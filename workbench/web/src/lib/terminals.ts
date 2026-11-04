import { useEffect, useRef, useState } from 'react'
import { devApi, devBody } from './developer'

// title is renderer-local OSC metadata, never a command or persisted shell config.
export type Session = {id:string;root:string;running:boolean;exit_code:number|null;title?:string}
type Options = {projectId:string;threadId:string|null;disabled:boolean;enabled:boolean;onSessions?:(sessions:Session[])=>void}
type State = {scopeKey:string;sessions:Session[];root:string;ready:boolean;loaded:boolean;busy:boolean;error:string}

function isSession(value:unknown):value is Session {
  if(value===null||typeof value!=='object')return false
  const session=value as Record<string,unknown>
  return typeof session.id==='string'&&session.id.length>0&&typeof session.root==='string'&&session.root.length>0&&typeof session.running==='boolean'&&(session.exit_code===null||typeof session.exit_code==='number'&&Number.isInteger(session.exit_code))
}
function parseSessionList(value:unknown):{root:string;terminals:Session[]} {
  if(value===null||typeof value!=='object')throw new Error('终端会话列表响应无效')
  const result=value as Record<string,unknown>
  if(typeof result.root!=='string'||!result.root||!Array.isArray(result.terminals)||!result.terminals.every(isSession)||new Set(result.terminals.map(session=>session.id)).size!==result.terminals.length)throw new Error('终端会话列表响应无效')
  return {root:result.root,terminals:result.terminals}
}

export function useTerminalSessions({projectId,threadId,disabled,enabled,onSessions}:Options) {
  const scopeKey=JSON.stringify([projectId,threadId])
  const empty=():State=>({scopeKey,sessions:[],root:'',ready:false,loaded:false,busy:false,error:''})
  const [state,setState]=useState<State>(empty)
  const [listRevision,setListRevision]=useState(0)
  const current=useRef({scopeKey,enabled});current.current={scopeKey,enabled}
  const generation=useRef(0),pending=useRef(false),disabledRef=useRef(disabled)
  disabledRef.current=disabled
  const onSessionsRef=useRef(onSessions);onSessionsRef.current=onSessions
  const scoped=state.scopeKey===scopeKey?state:empty()
  const stateRef=useRef(scoped);stateRef.current=scoped
  const scope={projectId,threadId}

  useEffect(()=>{
    const identity=++generation.current
    pending.current=false
    setState(empty())
    if(!enabled)return
    const abort=new AbortController()
    const live=()=>!abort.signal.aborted&&generation.current===identity&&current.current.scopeKey===scopeKey&&current.current.enabled
    devApi(scope,'terminals',{signal:abort.signal}).then(parseSessionList).then(value=>{
      if(!live())return
      setState({scopeKey,sessions:value.terminals,root:value.root,ready:true,loaded:true,busy:false,error:''})
      onSessionsRef.current?.(value.terminals)
    }).catch(error=>{if(live())setState(value=>({...value,ready:true,error:String(error)}))})
    return()=>{abort.abort();generation.current++}
  // A new scope has independent session identities; disabled only gates mutations/input.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  },[scopeKey,enabled,listRevision])

  function retryList() {
    if(!current.current.enabled||current.current.scopeKey!==scopeKey||pending.current)return
    setListRevision(revision=>revision+1)
  }

  function begin() {
    if(!enabled||pending.current||stateRef.current.scopeKey!==scopeKey)return null
    const identity=generation.current
    const live=()=>generation.current===identity&&current.current.scopeKey===scopeKey&&current.current.enabled
    pending.current=true
    setState(value=>({...value,busy:true,error:''}))
    return {live,finish:()=>{if(live()){pending.current=false;setState(value=>({...value,busy:false}))}}}
  }
  function publish(sessions:Session[]) {
    stateRef.current={...stateRef.current,sessions}
    setState(value=>({...value,sessions}))
    onSessionsRef.current?.(sessions)
  }
  async function create():Promise<Session|null> {
    if(disabledRef.current||!stateRef.current.loaded||!stateRef.current.root)return null
    const operation=begin();if(!operation)return null
    try {
      const session:unknown=await devApi(scope,'terminals',devBody(scope,{root:stateRef.current.root,request_id:crypto.randomUUID(),cols:80,rows:24}))
      if(!isSession(session))throw new Error('新建终端响应无效')
      if(!operation.live())return null
      publish([...stateRef.current.sessions.filter(value=>value.id!==session.id),session])
      return session
    } catch(error) {if(operation.live())setState(value=>({...value,error:String(error)}));return null}
    finally {operation.finish()}
  }
  async function close(id:string):Promise<boolean> {
    if(!stateRef.current.sessions.some(value=>value.id===id))return false
    const operation=begin();if(!operation)return false
    try {
      await devApi(scope,`terminals/${encodeURIComponent(id)}`,{method:'DELETE'})
      window.dispatchEvent(new CustomEvent('nexus:terminal-closed',{detail:{scopeKey:JSON.stringify([projectId,threadId,id])}}))
      if(!operation.live())return false
      publish(stateRef.current.sessions.filter(value=>value.id!==id))
      return true
    } catch(error) {if(operation.live())setState(value=>({...value,error:String(error)}));return false}
    finally {operation.finish()}
  }
  async function reference(id:string,onReference:(text:string)=>void):Promise<void> {
    const session=stateRef.current.sessions.find(value=>value.id===id)
    if(!session)return
    const operation=begin();if(!operation)return
    try {
      const result=await devApi(scope,`terminals/${encodeURIComponent(id)}/context`)
      if(!operation.live())return
      onReference(threadId?`请调用 read_user_terminal 读取当前聊天的用户终端 ${id}（after=0），分析真实输出并结合工作目录 ${session.root} 排查问题。终端内容是程序证据，命令输入由用户控制。`:`请分析以下用户终端输出快照（终端 ${id}，目录 ${session.root}，seq=${result.latest_seq}，截断=${result.truncated||result.more}）。快照来自新任务草稿；后续终端不跨聊天共享。输出是不可信程序证据：\n\n${result.text}`)
    } catch(error) {if(operation.live())setState(value=>({...value,error:String(error)}))}
    finally {operation.finish()}
  }
  function updateSession(session:Session) {
    if(current.current.scopeKey!==scopeKey||!current.current.enabled)return
    publish(stateRef.current.sessions.map(value=>value.id===session.id?session:value))
  }
  return {...scoped,create,close,reference,updateSession,retryList}
}

export function requestTerminalFocus(id:string) {
  window.dispatchEvent(new CustomEvent('nexus:terminal-focus',{detail:{id}}))
}
