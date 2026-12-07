import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { ChevronRight, Terminal, CircleDot } from 'lucide-react'
import type { RunEvent, RunTraceData } from '../types'
import { eventRows } from './Trajectory'
import { MarkdownMessage } from './MarkdownMessage'
import {isMainConversationEvent} from '../lib/conversation'
import {conversationDisclosure} from '../lib/conversation-presentation'
import {preserveTimelineAnchor} from '../lib/timeline-anchor'

// Keep a deliberate choice when a live turn becomes a history row. This is
// transient UI state: reloading restores the default, and no run data is edited.
const disclosureChoices=new Map<string,boolean>()
export function durationLabel(milliseconds: number) {
  const seconds=Math.max(0,Math.floor(milliseconds/1000))
  const hours=Math.floor(seconds/3600), minutes=Math.floor(seconds%3600/60), remainder=seconds%60
  if(milliseconds>0&&milliseconds<1000)return '不到 1 秒'
  return `${hours?`${hours} 小时 `:''}${minutes?`${minutes} 分钟 `:''}${remainder} 秒`
}
export function RunDetails({elapsedMs,trace,events=[],running=false,startedAt,children,hasFinalAnswer=false,answerStartedAtMs,interrupted=false,disclosureKey,presentation='chat'}: {elapsedMs?: number; trace?: RunTraceData; events?:RunEvent[]; running?:boolean; startedAt?:number|null;children?:ReactNode;hasFinalAnswer?:boolean;answerStartedAtMs?:number;interrupted?:boolean;disclosureKey?:string;presentation?:'chat'|'activity'}) {
  const [now,setNow]=useState(Date.now)
  const [choice,setChoice]=useState<boolean|undefined>(()=>disclosureKey?disclosureChoices.get(disclosureKey):undefined)
  const [diagnostics,setDiagnostics]=useState(false)
  const working=running&&(presentation==='activity'||!hasFinalAnswer)
  useEffect(()=>{if(!working)return;setNow(Date.now());const timer=window.setInterval(()=>setNow(Date.now()),1000);return()=>clearInterval(timer)},[working,startedAt])
  const source=trace?.events ?? events
  const hasChildren=children!==undefined
  // The children include our legacy metadata/empty-state fallback. Retain it
  // for old records; do not invent original agent items from their metadata.
  const policy=conversationDisclosure({hasFinalAssistantStarted:hasFinalAnswer,isTurnCancelled:interrupted,hasRenderableAgentItems:source.length>0||hasChildren||!!trace,allowCollapseBeforeFinal:presentation==='activity',preventAutoCollapse:presentation==='activity'&&running,persistedCollapsed:choice===undefined?undefined:!choice})
  const expanded=!policy.isCollapsed
  const rows=useMemo(()=>{
    if(!expanded||!diagnostics)return []
    // Only main-task text/calls already have a process entry. Keep child
    // events and their related outputs available in the run's diagnostics.
    const diagnosticEvents=hasChildren?source.filter(event=>!isMainConversationEvent(event)||!(event.kind.startsWith('assistant_message_')||['note','tool_call'].includes(event.kind))):source
    return eventRows(diagnosticEvents,'details',0)
  },[source,expanded,diagnostics,hasChildren])
  const eventTime=source.reduce((max,event)=>Math.max(max,event.at_ms ?? 0),0)
  const workTime=presentation==='chat'&&hasFinalAnswer&&!interrupted?answerStartedAtMs:undefined
  const elapsed=workTime ?? (working&&startedAt!=null ? Math.max(eventTime,now-startedAt) : elapsedMs ?? (eventTime || (startedAt!=null?Math.max(0,now-startedAt):undefined)))
  const legacy=trace&&!trace.events
  return <details className="run-details" data-collapsible={policy.shouldAllowCollapse} open={expanded} onToggle={event=>{const open=event.currentTarget.open;if(open!==expanded){if(!policy.shouldAllowCollapse){event.currentTarget.open=expanded;return}setChoice(open);if(disclosureKey){disclosureChoices.delete(disclosureKey);disclosureChoices.set(disclosureKey,open);if(disclosureChoices.size>200)disclosureChoices.delete(disclosureChoices.keys().next().value!)}}}}>
    <summary hidden={!policy.shouldAllowCollapse} onClick={event=>{if(!policy.shouldAllowCollapse)event.preventDefault();else preserveTimelineAnchor(event.currentTarget,event.nativeEvent)}}><span>{working?'运行中 · 已用时': '用时'} {elapsed===undefined?'未记录':durationLabel(elapsed)}</span><ChevronRight size={14}/></summary>
    <div className="run-details-body" role="region" aria-label="本轮运行详情">
      {expanded?children:null}
      {working&&presentation==='chat'?<div className="conversation-work-time" role="timer">{elapsed!==undefined&&elapsed>=1000?`已处理 ${durationLabel(elapsed)}`:'处理中'}</div>:null}
      {expanded&&source.length?<details className="run-diagnostics" onToggle={event=>setDiagnostics(event.currentTarget.open)}><summary>运行诊断<ChevronRight size={13}/></summary>{rows.map(row=>row.label==='助手'?<div className="run-detail-note" key={row.id}><MarkdownMessage content={row.text}/></div>:<details className={`run-detail-step ${row.error?'run-detail-step--error':''}`} key={row.id}>
        <summary>{row.label==='工具'?<Terminal size={15}/>:<CircleDot size={15}/>}<span>{row.label==='工具'?`调用工具 · ${row.text.split('  ')[0]}`:row.text}</span>{row.duration!==undefined?<small>{durationLabel(row.duration)}</small>:null}<ChevronRight size={13}/></summary>
        <pre>{row.detail}</pre>
      </details>)}</details>:null}
      {legacy?<><p className="run-detail-empty">旧版记录，仅保留了部分运行详情。</p>{trace.notes?.map((note,index)=><MarkdownMessage key={index} content={note}/>)}{trace.tools?.map((tool,index)=><details className="run-detail-step" key={index}><summary><Terminal size={15}/><span>{tool.tool} · {tool.status}</span></summary><pre>{tool.summary}{'\n'}{trace.outputs?.find(output=>output.callId===tool.callId)?.content}</pre></details>)}</>:null}
      {!source.length&&!legacy?<p className="run-detail-empty">{running?'正在等待运行事件…':'这轮没有保存可展示的运行详情。'}</p>:null}
    </div>
  </details>
}
