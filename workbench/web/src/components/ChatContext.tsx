import {useEffect,useLayoutEffect,useMemo,useRef,useState} from 'react'
import {createPortal} from 'react-dom'
import {Ellipsis,Link,Network,Plus,SquarePlus} from 'lucide-react'
import {AttachmentList} from './Attachments'
import {chatContext} from '../lib/chat-context'
import {devApi} from '../lib/developer'
import type {ConversationMessage,RunEvent} from '../types'
import '../chat-context.css'

type Changes={files:number;additions:number;deletions:number;untracked_files:number;binary_files:number;hidden:number;basis:'head'|'index'}
type Props={projectId:string;threadId:string|null;projectName:string;messages:ConversationMessage[];events:RunEvent[];disabled:boolean;sourceDisabled:boolean;running:boolean;onReview:()=>void;onTrace:()=>void;onAddSource:()=>boolean;onSources:()=>void;onHistory:()=>void}
function AgentAvatar({index}:{index:number}){
 return <svg className="chat-context-avatar" data-color={index%4} width="20" height="20" viewBox="0 0 24 24" aria-hidden="true">{Array.from({length:10},(_,petal)=><ellipse key={petal} cx="12" cy="5.5" rx="2.7" ry="5" transform={`rotate(${petal*36} 12 12)`} fill="currentColor" opacity={petal%2?.85:1}/>)}<circle cx="12" cy="12" r="3.5" fill="currentColor"/></svg>
}
export function ChatContext(props:Props){
 const [open,setOpen]=useState(false),[all,setAll]=useState(false),[showAgents,setShowAgents]=useState(false),[showActions,setShowActions]=useState(false),[showScope,setShowScope]=useState(false),[selectedSource,setSelectedSource]=useState<string|null>(null),[visibleCount,setVisibleCount]=useState(50),[refresh,setRefresh]=useState(0),[changes,setChanges]=useState<Changes>(),[error,setError]=useState(''),[sourceNotice,setSourceNotice]=useState('')
 const trigger=useRef<HTMLButtonElement>(null),card=useRef<HTMLElement>(null),[position,setPosition]=useState({left:12,top:48,maxHeight:600})
 const context=useMemo(()=>open?chatContext(props.messages,props.events):{attachments:[],sources:[],agents:[]},[open,props.messages,props.events]),completed=context.agents.filter(agent=>agent.status==='完成').length
 const source=context.sources.find(source=>source.id===selectedSource),sourceCount=context.attachments.length+context.sources.length
 const scopeNote=changes?`${changes.basis==='index'?'未创建首个提交，行数为已暂存内容。':'行数为已跟踪文本相对 HEAD 的变更。'}${changes.untracked_files?`另有 ${changes.untracked_files} 个未跟踪文件。`:''}${changes.binary_files?`${changes.binary_files} 个二进制文件未计行数。`:''}${changes.hidden?'部分受保护路径未统计。':''}`:''
 const close=(restore=false)=>{setOpen(false);setAll(false);setShowAgents(false);setShowActions(false);setShowScope(false);setSelectedSource(null);setVisibleCount(50);if(restore)trigger.current?.focus({preventScroll:true})}
 const action=(callback:()=>void)=>{close();callback()}
 useEffect(()=>{if(props.disabled)close()},[props.disabled])
 useEffect(()=>{
  if(!open)return
  let active=true;setChanges(undefined);setError('');setSourceNotice('')
  void devApi({projectId:props.projectId,threadId:props.threadId},'git/summary').then(value=>{if(active)setChanges(value)}).catch(()=>{if(active)setError('当前目录无法统计 Git 变更')})
  return()=>{active=false}
 },[open,props.projectId,props.threadId,props.running,refresh])
 useLayoutEffect(()=>{
  if(!open)return
  const place=()=>{const anchor=trigger.current?.closest('.workspace-header-tools')?.getBoundingClientRect(),box=card.current?.getBoundingClientRect();if(!anchor||!box)return;const maxHeight=Math.max(1,innerHeight-24),height=Math.min(box.height,maxHeight);setPosition({left:Math.max(12,Math.min(anchor.right-box.width,innerWidth-box.width-12)),top:Math.max(12,Math.min(anchor.bottom+8,innerHeight-height-12)),maxHeight})}
  place();const observer=new ResizeObserver(place);if(card.current)observer.observe(card.current);window.addEventListener('resize',place);window.addEventListener('scroll',place,true)
  return()=>{observer.disconnect();window.removeEventListener('resize',place);window.removeEventListener('scroll',place,true)}
 },[open])
 useEffect(()=>{
  if(!open)return
  window.dispatchEvent(new CustomEvent('nexus:surface-opened',{detail:'chat-context'}));card.current?.focus({preventScroll:true})
  const outside=(event:PointerEvent)=>{if(document.querySelector('dialog[open]'))return;if(!card.current?.contains(event.target as Node)&&!trigger.current?.contains(event.target as Node))close()}
  const other=(event:Event)=>{if((event as CustomEvent).detail!=='chat-context'&&(event as CustomEvent).detail!=='chat-context-menu')close()}
  const escape=(event:KeyboardEvent)=>{if(event.key==='Escape'&&!document.querySelector('dialog[open]')){event.preventDefault();event.stopPropagation();close(true)}}
  document.addEventListener('pointerdown',outside);document.addEventListener('keydown',escape);window.addEventListener('nexus:surface-opened',other)
  return()=>{document.removeEventListener('pointerdown',outside);document.removeEventListener('keydown',escape);window.removeEventListener('nexus:surface-opened',other)}
 },[open])
 return <><button ref={trigger} type="button" className="icon-button chat-context-trigger" aria-label="聊天上下文" title="聊天上下文" aria-expanded={open} aria-pressed={open} aria-controls={open?'chat-context-card':undefined} disabled={props.disabled} onClick={()=>open?close():setOpen(true)}><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><rect x="2.5" y="3.5" width="5" height="5" rx="1.7"/><rect x="2.5" y="15.5" width="5" height="5" rx="1.7"/><path d="M12 6h10M12 15h10M12 20h7"/></svg></button>{open?createPortal(<section id="chat-context-card" ref={card} tabIndex={-1} role="region" aria-label="聊天上下文" className="chat-context-card" style={position} onKeyDown={event=>{if(event.key==='Escape'&&!(event.target as HTMLElement).closest('dialog')){event.preventDefault();event.stopPropagation();close(true)}}}>
  <header><span>{props.projectName}</span><button type="button" className="icon-button" aria-label="上下文操作" title="上下文操作" aria-expanded={showActions} onClick={()=>setShowActions(value=>!value)}><Ellipsis size={19}/></button></header>
  {showActions?<div className="chat-context-actions"><button type="button" onClick={()=>{setRefresh(value=>value+1);setShowActions(false)}}>刷新上下文</button><button type="button" onClick={()=>{setShowScope(value=>!value);setShowActions(false)}}>查看变更统计范围</button><button type="button" onClick={()=>action(props.onHistory)}>查看运行记录</button></div>:null}
  <button type="button" className="chat-context-changes" title={scopeNote||undefined} onClick={()=>action(props.onReview)}><SquarePlus size={18}/><strong>变更</strong><span className="chat-context-stat">{changes?<><span className="chat-context-add">+{changes.additions.toLocaleString()}</span><span className="chat-context-delete">−{changes.deletions.toLocaleString()}</span></>:<small>{error||'读取中…'}</small>}</span></button>
  {showScope&&changes?<small className="chat-context-count-note">{scopeNote}</small>:null}
  <section className="chat-context-section"><h3>子智能体</h3>{context.agents.length?<><button type="button" className="chat-context-agents" aria-expanded={showAgents} onClick={()=>setShowAgents(value=>!value)}><span className="chat-context-avatars">{context.agents.slice(0,4).map((agent,index)=><AgentAvatar key={agent.id} index={index}/>)}</span><span>{completed===context.agents.length?`${completed} 完成`:`${context.agents.length} 个 · ${completed} 完成`}</span></button>{showAgents?<div className="chat-context-agent-list">{context.agents.map(agent=><div key={agent.id}><span title={agent.id}>子智能体 {agent.id.slice(0,8)}</span><small>{agent.status}</small></div>)}<button type="button" onClick={()=>action(props.onTrace)}>查看运行轨迹</button></div>:null}</>:<p>暂无子智能体</p>}</section>
  <section className="chat-context-section chat-context-sources"><h3>来源<button type="button" className="icon-button" aria-label="添加来源" disabled={props.sourceDisabled} title={props.sourceDisabled?'先保存文件草稿再添加来源':'添加来源'} onClick={()=>{if(props.onAddSource())close();else setSourceNotice('当前输入框暂时不能添加来源，请先结束录音或保存文件草稿。')}}><Plus size={20}/></button></h3>
   {sourceNotice?<p role="alert">{sourceNotice}</p>:null}
   <AttachmentList variant="rows" scope={{projectId:props.projectId,threadId:props.threadId}} items={context.attachments.slice(0,all?visibleCount:3)}/>
   {context.sources.slice(0,Math.max(0,(all?visibleCount:3)-context.attachments.length)).map(item=><button type="button" className="chat-context-source" key={item.id} aria-expanded={selectedSource===item.id} onClick={()=>setSelectedSource(value=>value===item.id?null:item.id)}><Network size={20}/><span>{item.name}</span></button>)}
   {source?<div className="chat-context-source-detail" role="region" aria-label={`来源 ${source.name}`}><strong>{source.name}</strong><p>此聊天中记录的来源{source.tools.length?'工具：':'。'}</p>{source.tools.length?<ul>{source.tools.slice(0,30).map(tool=><li key={tool}>{tool}</li>)}</ul>:null}{source.tools.length>30?<p>共 {source.tools.length} 项工具；完整记录见运行轨迹。</p>:null}<button type="button" onClick={()=>action(props.onTrace)}>查看运行轨迹</button><button type="button" onClick={()=>action(props.onSources)}>管理插件与连接</button></div>:null}
   {!sourceCount?<p>暂无来源</p>:null}
   {sourceCount?<button type="button" className="chat-context-view-all" aria-expanded={all} onClick={()=>{setAll(value=>!value);setSelectedSource(null)}}><Link size={19}/>{all?'收起':'查看全部'}</button>:null}
   {all&&sourceCount>visibleCount?<button type="button" className="chat-context-view-all" onClick={()=>setVisibleCount(value=>value+50)}>显示更多来源</button>:null}
  </section>
 </section>,document.body):null}</>
}
