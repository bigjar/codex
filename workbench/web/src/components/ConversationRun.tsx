import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { Check, ChevronRight, Circle, FilePenLine, FileText, FolderOpen, Globe, ListChecks, LoaderCircle, Package, Search, Terminal, Workflow, X } from 'lucide-react'
import type { RunEvent,RunTraceData,FileDelivery as Delivery } from '../types'
import {FileDelivery,FileDeliveryContext} from './FileDelivery'
import type {FileReference} from '../lib/file-reference'
import { conversationSegments, type TextSegment, type ToolSegment } from '../lib/conversation'
import {activitySummary,conversationPresentation,type ActivityGroup} from '../lib/conversation-presentation'
import { MarkdownMessage } from './MarkdownMessage'
import { durationLabel,RunDetails } from './RunDetails'
import {AttachmentList} from './Attachments'
import {AsyncHookJobs,ModelHookJobs} from './AsyncHookJobs'
import type {DevScope} from '../lib/developer'
import {preserveTimelineAnchor} from '../lib/timeline-anchor'

const toolNames: Record<string,string> = {
  browser_navigate:'打开网页',browser_snapshot:'查看页面',browser_fill:'填写内容',browser_click:'点击页面',browser_scroll:'滚动页面',browser_press_key:'按下按键',browser_close:'关闭浏览器',
  read_file:'读取文件',search_files:'搜索文件',list_files:'查看文件',run_command:'执行命令',run_check:'运行检查',apply_patch:'修改文件',write_file:'写入文件',web_search:'搜索网页',web_fetch:'查看网页',ptc:'执行工具流程',run_code:'执行工具流程',
}
const statuses = {running:'执行中',waiting:'等待确认',success:'已完成',error:'失败',denied:'已拒绝',stopped:'已停止'}
function toolIcon(tool:ToolSegment){
  if(tool.source)return Package
  if(['read_file'].includes(tool.tool))return FileText
  if(tool.tool==='list_files')return FolderOpen
  if(tool.tool==='search_files'||tool.tool==='web_search')return Search
  if(['apply_patch','write_file','delete_file'].includes(tool.tool))return FilePenLine
  if(tool.tool==='web_fetch'||tool.tool.startsWith('browser_'))return Globe
  if(tool.tool==='update_plan')return ListChecks
  if(['ptc','run_code'].includes(tool.tool))return Workflow
  return Terminal
}
const ToolOperation = memo(function ToolOperation({segment}: {segment: ToolSegment}) {
  const [expanded,setExpanded] = useState(false)
  const active = segment.status === 'running'
  const failed = segment.status === 'error' || segment.status === 'denied'
  const errorDetail=useMemo(()=>{
    if(!failed || !segment.output)return ''
    try {const value=JSON.parse(segment.output);return typeof value.error==='string'?value.error.slice(0,240):''}catch{return ''}
  },[failed,segment.output])
  const Icon = active ? LoaderCircle : failed ? X : segment.status === 'success' ? Check : Circle
  const ToolIcon=toolIcon(segment)
  const args = segment.args===undefined?'未记录完整输入参数':typeof segment.args === 'string' ? segment.args : JSON.stringify(segment.args,null,2)
  return <details className={`conversation-operation ${failed?'failed':''}`} data-call-id={segment.id} onToggle={event=>setExpanded(event.currentTarget.open)}>
    <summary onClick={event=>preserveTimelineAnchor(event.currentTarget,event.nativeEvent)}><span className="operation-icon"><ToolIcon size={16}/></span><span className="operation-caption"><span>{toolNames[segment.tool] ?? segment.tool}</span>{errorDetail?<small className="operation-error" role="note">{errorDetail}</small>:null}</span><span className="operation-status"><Icon size={13} className={active?'operation-spinning':''}/><span>{statuses[segment.status]}</span></span>{segment.duration!==undefined?<small className="operation-duration">{durationLabel(segment.duration)}</small>:null}<ChevronRight className="operation-chevron" size={13}/></summary>
    {expanded?<div className="operation-details"><div>{segment.tool}</div><pre>{`输入\n${args}${segment.summary?`\n\n原始摘要${segment.args===undefined?'（完整参数未记录）':''}\n${segment.summary}`:''}\n\n输出\n${segment.output || '暂无输出'}`}</pre></div>:null}
  </details>
})

const ToolActivity=memo(function ToolActivity({group}:{group:ActivityGroup}){
  const [expanded,setExpanded]=useState(false),summary=activitySummary(group.tools)
  return <details className="conversation-activity" data-activity-id={group.id} onToggle={event=>setExpanded(event.currentTarget.open)}>
    <summary onClick={event=>preserveTimelineAnchor(event.currentTarget,event.nativeEvent)}><span className="activity-icon">{summary.active?<LoaderCircle size={16} className="operation-spinning"/>:<Workflow size={16}/>}</span><span className="activity-label">{summary.text}</span>{summary.denied?<small className="activity-denied">{summary.denied>1?`${summary.denied} 项已拒绝`:'已拒绝'}</small>:summary.stopped?<small>已停止</small>:null}<ChevronRight className="activity-chevron" size={13}/></summary>
    {expanded?<div className="activity-operations" aria-label="工具调用明细">{group.tools.map(segment=><ToolOperation key={segment.id} segment={segment}/>)}</div>:null}
  </details>
})

function revealThrough(text: string, offset: number, length: number) {
  const end = Math.min(text.length, offset + length)
  const next = text.charCodeAt(end)
  return text.slice(0, next >= 0xdc00 && next <= 0xdfff ? end + 1 : end)
}

const ConversationText = memo(function ConversationText({segment, running, answer = false}: {segment: TextSegment; running: boolean; answer?: boolean}) {
  const streaming = running && !segment.complete
  const {text} = segment
  const [shown, setShown] = useState(() => streaming ? revealThrough(text, 0, 24) : text)
  const revealed = useRef(shown)
  const content = streaming && text.startsWith(shown) ? shown : text

  useEffect(() => {
    const reveal = (next: string) => {
      if (revealed.current === next) return
      revealed.current = next
      setShown(next)
    }
    const motion = window.matchMedia('(prefers-reduced-motion: reduce)')
    if (!streaming || !text.startsWith(revealed.current) || document.hidden || motion.matches) {
      reveal(text)
      return
    }
    if (revealed.current === text) return
    // Paint ordinary deltas a few words at a time. Catch up promptly on large
    // bursts without delaying tool events or the canonical completed message.
    const step = Math.max(24, Math.ceil((text.length - revealed.current.length) / 16))
    let frame = requestAnimationFrame(function advance() {
      reveal(revealThrough(text, revealed.current.length, step))
      if (revealed.current !== text) frame = requestAnimationFrame(advance)
    })
    const flush = () => {
      if (document.hidden || motion.matches) {
        cancelAnimationFrame(frame)
        reveal(text)
      }
    }
    document.addEventListener('visibilitychange', flush)
    motion.addEventListener('change', flush)
    return () => {
      cancelAnimationFrame(frame)
      document.removeEventListener('visibilitychange', flush)
      motion.removeEventListener('change', flush)
    }
  }, [streaming, text])

  return <div className={`conversation-segment${answer ? ' conversation-segment--answer' : ''}`} data-segment-id={segment.id}>
    <MarkdownMessage content={content}/>
  </div>
})

export function ConversationRun({events:liveEvents=[],content='',running=false,scope,delivery,runId,onOpenFile,filesDisabled=false,trace,elapsedMs,startedAt}: {events?: RunEvent[]; content?: string; running?: boolean;scope?:DevScope;delivery?:Delivery|null;runId?:string;onOpenFile?:(file:FileReference)=>void;filesDisabled?:boolean;trace?:RunTraceData;elapsedMs?:number;startedAt?:number|null}) {
  const events=trace?.events??liveEvents
  const savedDelivery=delivery??[...events].reverse().find(event=>event.kind==='run_complete'&&event.delivery)?.delivery
  const fileContext=useMemo(()=>onOpenFile?{
    open:(file:FileReference)=>{
      const recorded=savedDelivery?.files.some(entry=>entry.path===file.path)||savedDelivery?.changes.some(entry=>entry.path===file.path)
      onOpenFile({...file,runId:recorded?(savedDelivery?.run_id??runId):undefined})
    },
    files:savedDelivery?.files||[],disabled:filesDisabled
  }:null,[onOpenFile,savedDelivery,runId,filesDisabled])
  const segments = useMemo(()=>conversationSegments(events,content,running),[events,content,running])
  const {process,answers}=useMemo(()=>conversationPresentation(segments),[segments])
  const interrupted=events.some(event=>!event.agent_id&&(!event.role||event.role==='main')&&(event.kind==='error'||event.kind==='run_complete'&&['cancelled','failed','interrupted'].includes(event.status??'')))
  const turnKey=runId??savedDelivery?.run_id??events.find(event=>event.run_id)?.run_id
  const disclosureKey=turnKey?JSON.stringify([scope?.projectId,scope?.threadId,turnKey]):undefined
  return <FileDeliveryContext.Provider value={fileContext}><div className="conversation-segments" aria-label="本轮对话">
    <RunDetails key={disclosureKey??'turn'} disclosureKey={disclosureKey} events={events} trace={trace} elapsedMs={elapsedMs} startedAt={startedAt} running={running} hasFinalAnswer={answers.length>0} answerStartedAtMs={answers[0]?.startedAtMs} interrupted={interrupted}>
      <div className="conversation-process" aria-label="本轮操作过程">{process.map(segment=>segment.kind==='input'?<div className="running-user-input" key={segment.id}><small>补充要求</small><p>{segment.text}</p>{scope&&segment.attachments?<AttachmentList scope={scope} items={segment.attachments}/>:null}</div>:segment.kind==='activity'?<ToolActivity key={segment.id} group={segment}/>:<ConversationText key={segment.id} segment={segment} running={running}/>)}</div>
    </RunDetails>
    {answers.length?<div className="conversation-final" aria-label="最终答复">{answers.map(segment=><ConversationText key={segment.id} segment={segment} running={running} answer/>)}</div>:null}
    <AsyncHookJobs events={events} running={running}/>
    <ModelHookJobs events={events} running={running}/>
    <FileDelivery key={disclosureKey} delivery={savedDelivery} scope={scope} runId={turnKey} hasChecks={events.some(event=>event.kind==='verification'&&event.status!=='not_requested'||event.kind==='tool_result'&&event.ok===false)}/>
  </div></FileDeliveryContext.Provider>
}
