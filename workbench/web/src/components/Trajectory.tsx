import { useEffect, useMemo, useRef, useState } from 'react'
import { Clock3, Search } from 'lucide-react'
import type { ConversationMessage, RunEvent } from '../types'

type Row = { id: string; lane: number; label: string; text: string; detail: string; at?: number; duration?: number; round: string; error?: boolean }
const json = (value: unknown) => typeof value === 'string' ? value : JSON.stringify(value, null, 2)

export function eventRows(events: RunEvent[], prefix: string, offset: number): Row[] {
  const rows: Row[] = []
  const stopped = events.some((event) => event.kind === 'error')
  let round = `${prefix}-0`
  for (const [index, event] of events.entries()) {
    if (event.kind === 'agent_round_started') round = `${prefix}-${event.round}`
    const base = { id: `${prefix}-${index}`, at: event.at_ms === undefined ? undefined : offset + event.at_ms, round }
    if (event.kind === 'model_call_started' && (event.agent_id || event.role !== 'main')) {
      const related = events.filter(item => item.model_call_id === event.model_call_id)
      const end = related.find(item => item.kind === 'model_call_finished')
      const text = related.filter(item => item.kind === 'model_delta').map(item => item.text ?? '').join('')
      const label = ({summary: '摘要', review: '审查', research: '研究', code: '代码', tests: '测试'} as Record<string, string>)[event.role ?? ''] ?? '子任务'
      rows.push({...base, lane: 1, label, text: `${label} · ${event.model_name ?? ''} · ${text || (end ? end.status === 'completed' ? '已完成' : '未完成' : stopped ? '已停止' : '生成中')}`, detail: `${text}\n\n${json(event)}\n${json(related.find(item => item.kind === 'model_usage') ?? {})}`, duration: end?.at_ms !== undefined && event.at_ms !== undefined ? end.at_ms - event.at_ms : undefined})
    } else if (event.kind === 'assistant_message_started' || event.kind === 'assistant_message_completed' && !events.some(item=>item.kind==='assistant_message_started' && item.item_id===event.item_id && item.turn_id===event.turn_id)) {
      const related=events.filter(item=>item.item_id===event.item_id && item.turn_id===event.turn_id && item.source_run_id===event.source_run_id)
      const end=related.find(item=>item.kind==='assistant_message_completed')
      const text=end?.text ?? related.filter(item=>item.kind==='assistant_message_delta').map(item=>item.text ?? '').join('')
      if(text)rows.push({...base,lane:1,label:'助手',text,detail:text,duration:end?.at_ms!==undefined&&event.at_ms!==undefined?end.at_ms-event.at_ms:undefined})
    } else if (event.kind === 'model_usage') {
      const usage = event.usage ?? {}
      const input = usage.input_tokens ?? usage.prompt_tokens ?? '未记录'
      const output = usage.output_tokens ?? usage.completion_tokens ?? '未记录'
      const legacyEstimate = (usage.estimated_tokens ?? 0) > 0 ? ` / 估算 ${usage.estimated_tokens}` : ''
      const estimateLabel = event.estimated === true ? '（含估算）' : ''
      rows.push({...base, lane: 0, label: '用量', text: `${event.role ?? 'main'} · 输入 ${input} / 输出 ${output}${legacyEstimate} tokens${estimateLabel}`, detail: json(event)})
    } else if (event.kind === 'tool_call') {
      const related = events.filter((item) => item.call_id === event.call_id && item.source_run_id === event.source_run_id)
      const end = related.find((item) => item.kind === 'tool_result')
      const output = related.filter((item) => item.kind === 'tool_output_delta').map((item) => item.text ?? '').join('')
      const denied = related.some((item) => item.kind === 'approval_resolved' && item.approved === false)
      const status = denied ? '已拒绝' : end ? end.ok ? '已完成' : '失败' : stopped ? '执行已停止' : '执行中'
      const args = event.arguments === undefined ? event.summary ?? '' : json(event.arguments)
      const toolLabel = event.source ? `${event.source.plugin} / ${event.source.connector} / ${event.source.remote_tool}` : event.tool
      rows.push({ ...base, lane: 2, label: '工具', text: `${toolLabel}  ${args} → ${output || status}`, detail: `${toolLabel} · ${status}${event.parallel ? ' · 并行' : ''}\n\n输入\n${args}\n\n输出\n${output || '暂无输出'}`, error: denied || end?.ok === false || (!end && stopped), duration: end?.at_ms !== undefined && event.at_ms !== undefined ? end.at_ms - event.at_ms : undefined })
    } else if (event.kind === 'agent_round_started') {
      const end = events.find((item) => item.kind === 'agent_decision' && item.round === event.round)
      rows.push({ ...base, lane: 1, label: '模型', text: `第 ${event.round} 轮 · ${end ? end.decision === 'answer' ? '生成回答' : `调用 ${end.tool_count ?? 0} 个工具` : stopped ? '执行已停止' : '正在生成'}`, detail: json(end ?? event), duration: end?.at_ms !== undefined && event.at_ms !== undefined ? end.at_ms - event.at_ms : undefined })
    } else if (event.kind === 'plugin_hook_model') {
      if(events.slice(0,index).some(e=>e.evaluation_id===event.evaluation_id&&e.kind==='plugin_hook_model'))continue
      const related=events.filter(e=>e.evaluation_id===event.evaluation_id&&e.kind==='plugin_hook_model'),last=related.at(-1)??event
      rows.push({...base,lane:1,label:'模型检查',text:last.message??'插件模型检查',detail:json(related),error:!['pending','running','completed'].includes(last.status??'')})
    } else if (event.kind === 'plugin_hook_async') {
      if(events.slice(0,index).some(e=>e.hook_job_id===event.hook_job_id))continue
      const related=events.filter(e=>e.hook_job_id===event.hook_job_id),last=related.at(-1)??event
      rows.push({...base,lane:2,label:'后台检查',text:last.message??'后台插件检查',detail:json(related),error:!['scheduled','running','completed'].includes(last.status??'')})
    } else if (event.kind === 'plugin_hook_lifecycle') {
      if(event.phase_id && events.slice(0,index).some(e=>e.kind==='plugin_hook_lifecycle'&&e.phase_id===event.phase_id))continue
      const related=event.phase_id?events.filter(e=>e.kind==='plugin_hook_lifecycle'&&e.phase_id===event.phase_id):[event],last=related.at(-1)??event
      const interrupted=last.status==='running'&&stopped
      rows.push({...base,lane:0,label:'插件检查',text:interrupted?`插件 ${event.event_name??''} 检查已中断`:last.message??'插件生命周期检查',detail:json(related),error:interrupted||['failed','interrupted','blocked'].includes(last.status??'')})
    } else if (['note', 'context_loaded', 'memory_summary', 'error', 'plan_update', 'approval_required', 'approval_resolved', 'user_question_required'].includes(event.kind)) {
      const assistant = event.kind === 'note'
      const text = event.text ?? event.message ?? (event.kind === 'context_loaded' ? `恢复 ${event.context_messages ?? 0} 条上下文消息` : event.kind === 'memory_summary' ? '上下文已压缩' : event.kind === 'plan_update' ? '更新任务计划' : event.kind === 'approval_required' ? `等待批准：${event.summary ?? event.tool}` : event.kind === 'approval_resolved' ? event.approved ? '已批准' : '已拒绝' : '等待用户回答')
      rows.push({ ...base, lane: assistant ? 1 : 0, label: assistant ? '助手' : '上下文', text, detail: assistant ? text : json(event), error: event.kind === 'error' })
    }
  }
  return rows
}

export function Trajectory({ messages, events, running }: { messages: ConversationMessage[]; events: RunEvent[]; running: boolean }) {
  const listRef = useRef<HTMLDivElement>(null)
  const followRef = useRef(true)
  const [mode, setMode] = useState('时长')
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<string | null>(null)
  const rows = useMemo(() => {
    const result: Row[] = []
    let offset = 0
    for (const [messageIndex, message] of messages.entries()) {
      const prefix = `message-${message.id}`
      if (message.role === 'user') {
        result.push({ id: prefix, lane: 0, label: '输入', text: message.content, detail: message.content, at: messages[messageIndex + 1]?.run_trace?.events || messageIndex === messages.length - 1 && events.length ? offset : undefined, round: prefix })
        continue
      }
      const trace = message.run_trace
      if (trace?.events) result.push(...eventRows(trace.events, prefix, offset))
      else if (trace) {
        for (const [i, note] of trace.notes.entries()) result.push({ id: `${prefix}-note-${i}`, lane: 1, label: '助手', text: note, detail: `${note}\n\n旧版记录，未保存事件时间与交错顺序。`, round: prefix })
        for (const tool of trace.tools) {
          const output = trace.outputs.find((item) => item.callId === tool.callId)?.content ?? ''
          result.push({ id: `${prefix}-${tool.callId}`, lane: 2, label: '工具', text: `${tool.tool} ${tool.summary} → ${output}`, detail: `${tool.tool} · ${tool.status}\n${tool.summary}\n${output}\n\n旧版记录，未保存完整入参与事件时间。`, round: `${prefix}-${tool.round}`, error: tool.status === 'error' || tool.status === 'denied' })
        }
      }
      offset += message.elapsed_ms ?? 0
      if (message.content) result.push({ id: prefix, lane: 1, label: '助手', text: message.content, detail: message.content, at: trace?.events ? offset : undefined, round: prefix })
    }
    result.push(...eventRows(events, 'live', offset))
    return result
  }, [messages, events])
  useEffect(() => {
    if (running && followRef.current && listRef.current) listRef.current.scrollTop = listRef.current.scrollHeight
  }, [events, running])
  const filtered = rows.filter((row) => `${row.text} ${row.detail}`.toLowerCase().includes(query.toLowerCase()))
  const total = Math.max(1, messages.reduce((sum, message) => sum + (message.elapsed_ms ?? 0), 0), ...rows.map((row) => (row.at ?? 0) + (row.duration ?? 0)))
  const rounds = [...new Set(rows.map((row) => row.round))]
  const locate = (id: string) => { setSelected(id); document.getElementById(id)?.scrollIntoView({ block: 'center', behavior: 'smooth' }) }
  return <section className="trajectory" aria-label="执行轨迹">
    <div className="trajectory-toolbar"><div className="trajectory-modes">{['时长', '轮次', '调用'].map((item) => <button aria-pressed={mode === item} className={mode === item ? 'selected' : ''} key={item} onClick={() => setMode(item)}>{item === '时长' ? <Clock3 size={12} /> : null}{item}</button>)}</div><label className="trajectory-search"><Search size={13} /><input aria-label="搜索轨迹" placeholder="搜索" value={query} onChange={(event) => setQuery(event.target.value)} /></label></div>
    <div className="trajectory-overview"><div className="trajectory-lanes"><span>输入</span><span>模型</span><span>工具</span></div><div className="trajectory-bars">{filtered.map((row) => {
      const index = rows.indexOf(row)
      const left = mode === '时长' && row.at !== undefined ? row.at / total * 98 : mode === '轮次' ? (rounds.indexOf(row.round) + rows.filter((r, i) => i < index && r.round === row.round).length / Math.max(1, rows.filter((r) => r.round === row.round).length)) / rounds.length * 98 : index / Math.max(1, rows.length) * 98
      const width = mode === '时长' && row.duration !== undefined ? Math.max(.3, row.duration / total * 98) : Math.min(2.5, Math.max(.3, 80 / Math.max(1, rows.length)))
      return <button key={row.id} title={`${row.label} · ${row.text.slice(0, 150)}`} aria-label={`定位${row.label}：${row.text.slice(0, 50)}`} className={`trajectory-bar lane-${row.lane} ${row.error ? 'failed' : ''}`} style={{ left: `${left}%`, width: `${width}%`, top: row.lane * 15 + 5 }} onClick={() => locate(row.id)} />
    })}</div></div>
    {messages.some((message) => message.role === 'assistant' && !message.run_trace?.events) ? <div className="trajectory-legacy">包含旧版记录：部分执行事件、时间和入参未保存。</div> : null}
    <div className="trajectory-list" ref={listRef} onScroll={(event) => { const list = event.currentTarget; followRef.current = list.scrollHeight - list.scrollTop - list.clientHeight < 40 }}>{filtered.length ? filtered.map((row) => <details id={row.id} key={row.id} open={selected === row.id} className={`trajectory-row ${row.error ? 'failed' : ''}`}><summary onClick={(event) => { event.preventDefault(); setSelected(selected === row.id ? null : row.id) }}><span className="trajectory-time">{row.at === undefined ? '—' : `${(row.at / 1000).toFixed(1)}s`}</span><span className={`trajectory-tag lane-${row.lane}`}>{row.label}</span><span className="trajectory-line">{row.text}</span>{row.duration !== undefined ? <small>{(row.duration / 1000).toFixed(1)}s</small> : null}</summary><pre>{row.detail}</pre></details>) : <div className="trajectory-empty">{query ? '没有匹配的轨迹' : running ? '正在等待执行事件…' : '发送消息后，在这里查看执行轨迹'}</div>}</div>
    <footer className="trajectory-footer">{running ? '正在执行 · ' : ''}{rows.filter((row) => row.label === '模型').length || (messages.some((message) => message.role === 'assistant' && !message.run_trace?.events) ? '—' : 0)} 轮模型 · {rows.filter((row) => row.label === '工具').length} 次调用 · {(total / 1000).toFixed(1)} 秒{query ? ` · ${filtered.length} 条匹配` : ''}</footer>
  </section>
}
