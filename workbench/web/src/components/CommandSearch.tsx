import {useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode} from 'react'
import {createPortal} from 'react-dom'
import {File, FolderOpen, MessageCircle, Search, Settings, SquarePen, Terminal} from 'lucide-react'
import type {Project} from './ProjectFiles'
import type {Thread} from '../types'
import {devApi} from '../lib/developer'
import './command-search.css'

type Mode = 'all' | 'actions' | 'chats' | 'files' | 'text'
type FileMatch = {path:string;name?:string;line?:number;column?:number;text?:string}
type SearchState = {key:string;matches:{thread_id:string;snippet:string}[];files:FileMatch[];text:FileMatch[];errors:string[];limited:boolean;loading:boolean}
type Props = {open:boolean;onClose:()=>void;projects:Project[];threads:Thread[];projectId:string;threadId:string|null;busy:boolean;onChat:(id:string)=>void;onNew:()=>void;onFolder:()=>void;onFile:(projectId:string,path:string,line?:number,column?:number)=>void;onSettings:()=>void;onTerminal:()=>void}
type Item = {id:string;label:string;detail?:string;group:string;icon:ReactNode;shortcut?:string;disabled?:boolean;run:()=>void}
const modes:Mode[]=['all','actions','chats','files','text']
const labels:Record<Mode,string>={all:'All',actions:'Actions',chats:'Chats',files:'Files',text:'Text'}
const placeholders:Record<Mode,string>={all:'搜索聊天或运行命令',actions:'搜索操作',chats:'搜索聊天',files:'搜索文件',text:'搜索文件内容'}
const emptyState=(key:string):SearchState=>({key,matches:[],files:[],text:[],errors:[],limited:false,loading:true})

export function CommandSearch({open,onClose,projects,threads,projectId,threadId,busy,onChat,onNew,onFolder,onFile,onSettings,onTerminal}:Props) {
  const dialog=useRef<HTMLDialogElement>(null),input=useRef<HTMLInputElement>(null),list=useRef<HTMLDivElement>(null),restore=useRef<HTMLElement|null>(null)
  const id=useId(),[query,setQuery]=useState(''),[mode,setMode]=useState<Mode>('all'),[location,setLocation]=useState(projectId),[selection,setSelection]=useState(''),[state,setState]=useState<SearchState>(emptyState(''))
  const queryText=query.trim(),needle=queryText.toLocaleLowerCase(),scope={projectId:location,threadId:location===projectId?threadId:null}
  const project=projects.find(p=>p.id===location),canSearchFiles=Boolean(project?.available&&!project.closed&&!project.projectless)
  const identity=JSON.stringify([open,queryText,mode,location,scope.threadId,project?.path,project?.folders])
  useLayoutEffect(()=>{
    const element=dialog.current;if(!element)return
    if(open&&!element.open){restore.current=document.activeElement instanceof HTMLElement?document.activeElement:null;setQuery('');setMode('all');setLocation(projectId);setSelection('');window.dispatchEvent(new CustomEvent('nexus:surface-opened',{detail:id}));element.showModal();input.current?.focus()}
    if(!open&&element.open){element.close();if(restore.current?.isConnected)restore.current.focus({preventScroll:true})}
  },[open,projectId,id])
  useEffect(()=>()=>{dialog.current?.close()},[])
  useEffect(()=>{
    if(!open||!queryText){setState({...emptyState(identity),loading:false});return}
    const controller=new AbortController();setState(emptyState(identity))
    const timer=setTimeout(()=>{
      const read=async(url:string)=>{const response=await fetch(url,{signal:controller.signal}),value=await response.json();if(!response.ok)throw Error(value.detail||'搜索失败');return value}
      const tasks:{kind:'matches'|'files'|'text';request:Promise<any>}[]=[]
      if(mode==='all'||mode==='chats')tasks.push({kind:'matches',request:read('/api/threads/search?'+new URLSearchParams({q:queryText,limit:'50'}))})
      if(canSearchFiles&&(mode==='all'||mode==='files'))tasks.push({kind:'files',request:devApi(scope,'files/search',{signal:controller.signal},{q:queryText,kind:'path',limit:'50'})})
      if(canSearchFiles&&(mode==='all'||mode==='text'))tasks.push({kind:'text',request:devApi(scope,'files/search',{signal:controller.signal},{q:queryText,kind:'content',limit:'50'})})
      void Promise.allSettled(tasks.map(task=>task.request)).then(results=>{
        if(controller.signal.aborted)return
        const next={...emptyState(identity),loading:false}
        results.forEach((result,index)=>{const task=tasks[index];if(result.status==='rejected'){next.errors.push(`${task.kind==='matches'?'聊天':task.kind==='files'?'文件':'正文'}：${String(result.reason)}`);return}
          const value=result.value,rows=task.kind==='matches'?value.matches:value.results
          if(!Array.isArray(rows)){next.errors.push('搜索响应无效');return}
          if(task.kind==='matches')next.matches=rows;else next[task.kind]=rows
          next.limited ||= Boolean(value.truncated||value.limited)
        });setState(next)
      })
    },200)
    return()=>{clearTimeout(timer);controller.abort()}
  },[identity,canSearchFiles])
  const current=state.key===identity?state:emptyState(identity)
  const finish=(run:()=>void)=>{onClose();requestAnimationFrame(run)}
  const actions:Item[]=[
    {id:'new',label:'新聊天',group:'快捷操作',icon:<SquarePen/>,shortcut:'⌘N',disabled:busy,run:onNew},
    {id:'folder',label:'打开文件夹',group:'快捷操作',icon:<FolderOpen/>,shortcut:'⌘O',disabled:busy,run:onFolder},
    {id:'settings',label:'设置',group:'操作',icon:<Settings/>,run:onSettings},
    {id:'terminal',label:'切换终端面板',group:'操作',icon:<Terminal/>,run:onTerminal}
  ]
  const items:Item[]=[]
  if(mode==='all'||mode==='actions')items.push(...actions.filter(action=>needle?`${action.label} ${action.id}`.toLocaleLowerCase().includes(needle):mode==='actions'||action.group==='快捷操作'))
  if(mode==='all'||mode==='chats'){
    const snippets=new Map(current.matches.map(match=>[match.thread_id,match.snippet]))
    const chats=threads.filter(thread=>!thread.archived&&(!needle||thread.title.toLocaleLowerCase().includes(needle)||projects.find(p=>p.id===thread.workspace_id)?.name.toLocaleLowerCase().includes(needle)||snippets.has(thread.id))).sort((a,b)=>(Date.parse(b.updated_at||'')||0)-(Date.parse(a.updated_at||'')||0)).slice(0,needle?50:10)
    items.push(...chats.map(thread=>({id:'chat:'+thread.id,label:thread.title,detail:snippets.get(thread.id),group:needle?'聊天':'最近聊天',icon:<MessageCircle/>,shortcut:projects.find(p=>p.id===thread.workspace_id&&!p.projectless)?.name||'临时',disabled:busy,run:()=>onChat(thread.id)})))
  }
  for(const kind of ['files','text'] as const)if(mode==='all'||mode===kind)items.push(...current[kind].map((file,index)=>({id:`${kind}:${file.path}:${file.line||0}:${index}`,label:file.path,detail:file.text,group:kind==='files'?'文件':'文件内容',icon:<File/>,shortcut:file.line?String(file.line):undefined,disabled:busy,run:()=>onFile(location,file.path,file.line,file.column)})))
  const enabled=items.filter(item=>!item.disabled),selected=enabled.find(item=>item.id===selection)||enabled[0]
  useEffect(()=>{if(selected)list.current?.querySelector(`[data-result-id="${CSS.escape(selected.id)}"]`)?.scrollIntoView({block:'nearest'})},[selected?.id])
  const changeMode=(next:Mode)=>{setMode(next);setSelection('');input.current?.focus()}
  return createPortal(<dialog ref={dialog} className="command-search" aria-label="搜索聊天或运行命令" onCancel={event=>{event.preventDefault();onClose()}} onClick={event=>{if(event.target===event.currentTarget){const r=event.currentTarget.getBoundingClientRect();if(event.clientX<r.left||event.clientX>r.right||event.clientY<r.top||event.clientY>r.bottom)onClose()}}} onKeyDown={event=>{
    if(event.nativeEvent.isComposing||event.keyCode===229)return
    if(event.key==='F6'){event.preventDefault();if(event.target===input.current)dialog.current?.querySelector<HTMLSelectElement>('select')?.focus();else input.current?.focus();return}
    if((event.metaKey||event.ctrlKey)&&event.key.toLowerCase()==='k'){event.preventDefault();event.stopPropagation();onClose();return}
    if(event.key==='Escape'){event.preventDefault();event.stopPropagation();onClose();return}
    if((event.key==='ArrowDown'||event.key==='ArrowUp')&&event.target instanceof HTMLInputElement){event.preventDefault();const index=enabled.findIndex(item=>item.id===selected?.id),next=(index+(event.key==='ArrowDown'?1:-1)+enabled.length)%enabled.length;setSelection(enabled[next]?.id||'');return}
    if(event.key==='Enter'&&event.target===input.current){event.preventDefault();if(selected)finish(selected.run);return}
    if(event.key==='Tab'&&event.target===input.current&&!event.altKey&&!event.ctrlKey&&!event.metaKey){event.preventDefault();changeMode(modes[(modes.indexOf(mode)+(event.shiftKey?-1:1)+modes.length)%modes.length])}
  }}>
    <input ref={input} className="command-search-input" aria-label="搜索聊天或运行命令" aria-controls={id+'-results'} aria-activedescendant={selected?id+'-'+selected.id:undefined} role="combobox" aria-expanded={open} aria-autocomplete="list" placeholder={placeholders[mode]} value={query} maxLength={160} autoComplete="off" onChange={event=>{setQuery(event.target.value);setSelection('')}}/>
    <div ref={list} className="command-search-results" id={id+'-results'} role="listbox" aria-label="搜索结果">
      {items.map((item,index)=><div key={item.id}>{items[index-1]?.group!==item.group&&<div className="command-search-heading" aria-hidden="true">{item.group}</div>}<button type="button" role="option" id={id+'-'+item.id} data-result-id={item.id} aria-selected={item.id===selected?.id} disabled={item.disabled} tabIndex={-1} onMouseMove={()=>{if(!item.disabled)setSelection(item.id)}} onClick={()=>finish(item.run)}><span className="command-search-icon">{item.icon}</span><span className="command-search-label"><span>{item.label}</span>{item.detail&&<small>{item.detail}</small>}</span>{item.shortcut&&<span className={item.group==='快捷操作'?'command-search-shortcut':'command-search-accessory'}>{item.shortcut}</span>}</button></div>)}
      {!items.length&&!current.loading&&<div className="command-search-empty">{(mode==='files'||mode==='text')&&!canSearchFiles?'选择项目文件夹以搜索文件':!queryText&&(mode==='files'||mode==='text')?'输入关键词搜索当前项目':'没有匹配结果'}</div>}
    </div>
    {queryText&&current.loading&&<p role="status" className="command-search-status">正在搜索…</p>}
    {current.errors.length>0&&<p role="alert" className="command-search-error">{current.errors.join('；')}</p>}
    {current.limited&&<p role="status" className="command-search-status">结果较多，请缩小搜索范围</p>}
    <footer className="command-search-footer"><div role="tablist" aria-label="搜索范围">{modes.map(value=><button key={value} type="button" role="tab" aria-selected={mode===value} tabIndex={mode===value?0:-1} onClick={()=>changeMode(value)} onKeyDown={event=>{if(event.key==='ArrowRight'||event.key==='ArrowLeft'){event.preventDefault();changeMode(modes[(modes.indexOf(mode)+(event.key==='ArrowRight'?1:-1)+modes.length)%modes.length])}}}>{labels[value]}</button>)}</div>{(mode==='all'||mode==='files'||mode==='text')&&<select aria-label="搜索位置" value={location} onChange={event=>{setLocation(event.target.value);setSelection('')}}><option value={projectId}>{projects.find(p=>p.id===projectId)?.name||'当前项目'}</option>{projects.filter(p=>p.id!==projectId&&!p.closed&&p.available&&!p.projectless).map(p=><option key={p.id} value={p.id}>{p.name}</option>)}</select>}</footer>
  </dialog>,document.body)
}
