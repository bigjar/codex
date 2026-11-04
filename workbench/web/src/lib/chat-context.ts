import type {ConversationMessage, RunEvent} from '../types'

export function chatContext(messages:ConversationMessage[], live:RunEvent[]) {
 const events=[...messages.flatMap(message=>message.run_trace?.events||[]),...live]
 const attachments=[...new Map(messages.flatMap(message=>message.attachments||[]).map(item=>[item.id,item])).values()]
 const sources=new Map<string,{id:string;name:string;tools:string[]}>(),agents=new Map<string,{id:string;status:string}>()
 for(const event of events){
  const source=event.source?.plugin?{id:'plugin:'+event.source.plugin,name:event.source.plugin}:event.plugin_name?{id:'plugin:'+event.plugin_name,name:event.plugin_name}:event.connector?.id?{id:'connector:'+event.connector.id,name:event.connector.name||event.connector.id}:null
  if(source){const value=sources.get(source.id)||{...source,tools:[]};if(event.source?.remote_tool&&!value.tools.includes(event.source.remote_tool))value.tools.push(event.source.remote_tool);sources.set(source.id,value)}
  if(!event.agent_id)continue
  const id=event.agent_id,previous=agents.get(id),native=event as RunEvent&{event?:{type?:string;params?:{turn?:{status?:string}}}}
  let status=previous?.status||'未记录完成状态'
  if(native.event?.type==='turn/started')status='进行中'
  if(native.event?.type==='turn/completed')status=({completed:'完成',failed:'失败',interrupted:'已中断'} as Record<string,string>)[native.event.params?.turn?.status||'']||'未记录完成状态'
  if(/^(?:child|agent|subagent)_(?:completed|finished|failed|cancelled)$/.test(event.kind))status=event.kind.endsWith('failed')?'失败':event.kind.endsWith('cancelled')?'已取消':event.status==='completed'?'完成':'未记录完成状态'
  agents.set(id,{id,status})
 }
 return {attachments,sources:[...sources.values()],agents:[...agents.values()]}
}
