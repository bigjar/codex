import { useEffect, useMemo, useState } from 'react'
import { ChevronRight, Terminal, CircleDot } from 'lucide-react'
import type { RunEvent, RunTraceData } from '../types'
import { eventRows } from './Trajectory'
import { MarkdownMessage } from './MarkdownMessage'

export function durationLabel(milliseconds: number) {
  const seconds=Math.max(0,Math.floor(milliseconds/1000))
  const hours=Math.floor(seconds/3600), minutes=Math.floor(seconds%3600/60), remainder=seconds%60
  if(milliseconds>0&&milliseconds<1000)return '不到 1 秒'
  return `${hours?`${hours} 小时 `:''}${minutes?`${minutes} 分钟 `:''}${remainder} 秒`
}
export function RunDetails({elapsedMs,trace,events=[],running=false,startedAt}: {elapsedMs?: number; trace?: RunTraceData; events?:RunEvent[]; running?:boolean; startedAt?:number|null}) {
  const [now,setNow]=useState(Date.now)
  useEffect(()=>{setNow(Date.now());if(!running)return;const timer=window.setInterval(()=>setNow(Date.now()),1000);return()=>clearInterval(timer)},[running,startedAt])
  const source=trace?.events ?? events
  const rows=useMemo(()=>eventRows(source,'details',0),[source])
  const eventTime=source.reduce((max,event)=>Math.max(max,event.at_ms ?? 0),0)
  const elapsed=running&&startedAt ? Math.max(eventTime,now-startedAt) : elapsedMs ?? (eventTime || (startedAt?Math.max(0,now-startedAt):undefined))
  const legacy=trace&&!trace.events
  return <details className="run-details">
    <summary><span>{running?'运行中 · 已用时': '用时'} {elapsed===undefined?'未记录':durationLabel(elapsed)}</span><ChevronRight size={14}/></summary>
    <div className="run-details-body" role="region" aria-label="本轮运行详情">
      {rows.map(row=>row.label==='助手'?<div className="run-detail-note" key={row.id}><MarkdownMessage content={row.text}/></div>:<details className={`run-detail-step ${row.error?'run-detail-step--error':''}`} key={row.id}>
        <summary>{row.label==='工具'?<Terminal size={15}/>:<CircleDot size={15}/>}<span>{row.label==='工具'?`调用工具 · ${row.text.split('  ')[0]}`:row.text}</span>{row.duration!==undefined?<small>{durationLabel(row.duration)}</small>:null}<ChevronRight size={13}/></summary>
        <pre>{row.detail}</pre>
      </details>)}
      {legacy?<><p className="run-detail-empty">旧版记录，仅保留了部分运行详情。</p>{trace.notes?.map((note,index)=><MarkdownMessage key={index} content={note}/>)}{trace.tools?.map((tool,index)=><details className="run-detail-step" key={index}><summary><Terminal size={15}/><span>{tool.tool} · {tool.status}</span></summary><pre>{tool.summary}{'\n'}{trace.outputs?.find(output=>output.callId===tool.callId)?.content}</pre></details>)}</>:null}
      {!rows.length&&!legacy?<p className="run-detail-empty">{running?'正在等待运行事件…':'这轮没有保存可展示的运行详情。'}</p>:null}
    </div>
  </details>
}
