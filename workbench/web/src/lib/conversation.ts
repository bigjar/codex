import type { RunEvent } from '../types'

export type TextSegment = { kind: 'text'; id: string; text: string; phase?: RunEvent['phase']; complete: boolean; startedAtMs?: number }
export type ToolSegment = { kind: 'tool'; id: string; tool: string; summary: string; args: unknown; output: string; status: 'running' | 'waiting' | 'success' | 'error' | 'denied' | 'stopped'; at?: number; duration?: number; source?:RunEvent['source']; parentId?:string; batchId?:string|null }
export type InputSegment={kind:'input';id:string;text:string;attachments?:RunEvent['attachments']}
export type ConversationSegment = TextSegment | ToolSegment | InputSegment
export const isMainConversationEvent=(event:RunEvent)=>!event.agent_id&&(!event.role||event.role==='main')

// Both live and persisted events use this projection. Lifecycle snapshots replace
// deltas, and replayed seq values never duplicate text or tool operations.
export function conversationSegments(events: RunEvent[], finalContent = '', running = false): ConversationSegment[] {
  const segments: ConversationSegment[] = []
  const messages = new Map<string, TextSegment>()
  const tools = new Map<string, ToolSegment>()
  const seen = new Set<string>()
  const main = isMainConversationEvent
  const canonical = events.some(event => main(event) && event.kind.startsWith('assistant_message_'))
  let legacy: TextSegment | undefined
  const textSegment = (id: string) => {
    let segment = messages.get(id)
    if (!segment) { segment = {kind:'text',id,text:'',complete:false}; messages.set(id,segment); segments.push(segment) }
    return segment
  }
  for (const [index,event] of events.entries()) {
    if (event.seq !== undefined) {
      const key = `${event.run_id ?? ''}:${event.source_run_id ?? ''}:${event.seq}`
      if (seen.has(key)) continue
      seen.add(key)
    }
    if (!main(event)) continue
    if(event.kind==='user_input'){segments.push({kind:'input',id:`input:${event.input_id||index}`,text:event.text||'',attachments:event.attachments});continue}
    if (event.kind.startsWith('assistant_message_') && event.item_id) {
      const segment = textSegment(`message:${event.turn_id ?? ''}:${event.item_id}`)
      if (event.phase != null) segment.phase = event.phase
      if (event.kind !== 'assistant_message_completed') segment.startedAtMs ??= event.at_ms
      if (event.kind === 'assistant_message_delta' && !segment.complete) segment.text += event.text ?? ''
      if (event.kind === 'assistant_message_completed') { segment.text = event.text ?? segment.text; segment.complete = true }
    } else if (event.kind === 'note' || (!canonical && event.kind === 'status' && event.label && !event.label.startsWith('Codex '))) {
      if (legacy && legacy.text.trim() === (event.text ?? event.label ?? '').trim()) {
        legacy.complete = true; legacy.phase = 'commentary'; legacy = undefined
        continue
      }
      const segment = textSegment(`note:${index}`)
      segment.text = event.text ?? event.label ?? ''; segment.complete = true; segment.phase = 'commentary'
      legacy = undefined
    } else if (!canonical && event.kind === 'model_delta') {
      legacy ??= textSegment(`draft:${index}`)
      legacy.text += event.text ?? ''
    } else if (!canonical && event.kind === 'model_token') {
      legacy ??= textSegment(`answer:${index}`)
      legacy.text = event.text ?? legacy.text; legacy.complete = true; legacy.phase = 'final_answer'
    } else if (['agent_round_started','model_call_started'].includes(event.kind)) {
      if (legacy) legacy.complete = true
      legacy = undefined
    }
    const callKey = `${event.source_run_id ?? ''}:${event.call_id ?? ''}`
    if (event.kind === 'tool_call') {
      legacy = undefined
      if (!tools.has(callKey)) {
        const segment: ToolSegment = {kind:'tool',id:`tool:${callKey}`,tool:event.tool ?? '工具',summary:event.summary ?? '',args:event.arguments,output:'',status:'running',at:event.at_ms,source:event.source,parentId:event.parent_id,batchId:event.batch_id}
        tools.set(callKey,segment); segments.push(segment)
      }
    }
    const tool = tools.get(callKey)
    if (!tool) continue
    if (event.kind === 'tool_output_delta') tool.output += event.text ?? ''
    if (event.kind === 'approval_required' || event.kind === 'user_question_required') tool.status = 'waiting'
    if (event.kind === 'approval_resolved') tool.status = event.approved === false ? 'denied' : 'running'
    if (event.kind === 'tool_result') {
      if (tool.status !== 'denied') tool.status = event.ok === false ? 'error' : 'success'
      if (!tool.output && event.result) tool.output = event.result
      if (event.at_ms !== undefined && tool.at !== undefined) tool.duration = Math.max(0,event.at_ms-tool.at)
    }
  }
  if (!running) for (const segment of segments) {
    if (segment.kind === 'text') segment.complete = true
    else if (segment.kind==='tool' && (segment.status === 'running' || segment.status === 'waiting')) segment.status = 'stopped'
  }
  const last = segments.at(-1)
  if (finalContent) {
    if (last?.kind === 'text' && last.text.trim() === finalContent.trim()) { last.text = finalContent; last.phase = 'final_answer'; last.complete = true }
    else segments.push({kind:'text',id:'final-answer',text:finalContent,phase:'final_answer',complete:true})
  }
  return segments.filter(segment => segment.kind !== 'text' || segment.text.trim())
}
