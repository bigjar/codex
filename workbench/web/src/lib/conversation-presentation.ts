import type {ConversationSegment,ToolSegment} from './conversation'

export type ActivityGroup={kind:'activity';id:string;tools:ToolSegment[]}
export type ProcessItem=Exclude<ConversationSegment,ToolSegment>|ActivityGroup

// Same input/override precedence as the verified shipped uM policy. The view
// chooses chat/activity explicitly; a running chat does not offer a toggle.
export function conversationDisclosure({hasFinalAssistantStarted,isTurnCancelled,hasRenderableAgentItems,allowCollapseBeforeFinal=false,forceExpanded=false,preventAutoCollapse,persistedCollapsed}:{hasFinalAssistantStarted:boolean;isTurnCancelled:boolean;hasRenderableAgentItems:boolean;allowCollapseBeforeFinal?:boolean;forceExpanded?:boolean;preventAutoCollapse?:boolean;persistedCollapsed?:boolean}){
  const shouldAllowCollapse=(allowCollapseBeforeFinal||hasFinalAssistantStarted&&!isTurnCancelled)&&hasRenderableAgentItems
  return {shouldAllowCollapse,isCollapsed:shouldAllowCollapse&&!forceExpanded&&(persistedCollapsed??!preventAutoCollapse)}
}

// Only an explicit final phase (or the saved result projected as that phase)
// leaves the activity area. A commentary-only interruption has no final answer.
export function conversationPresentation(segments:ConversationSegment[]){
  let boundary=segments.length
  while(boundary>0){
    const segment=segments[boundary-1]
    if(segment.kind!=='text'||segment.phase!=='final_answer')break
    boundary--
  }
  const answers=segments.slice(boundary) as Extract<ConversationSegment,{kind:'text'}>[]
  const finalTexts=new Set(answers.map(segment=>segment.text.trim()))
  const process:ProcessItem[]=[]
  for(const segment of segments.slice(0,boundary)){
    // Verification notes can follow the canonical final before the stored
    // result arrives. Keep those notes, without rendering the final twice.
    if(segment.kind==='text'&&segment.phase==='final_answer'&&finalTexts.has(segment.text.trim()))continue
    const last=process.at(-1)
    if(segment.kind==='tool'){
      if(last?.kind==='activity')last.tools.push(segment)
      else process.push({kind:'activity',id:`activity:${segment.id}`,tools:[segment]})
    }else process.push(segment)
  }
  return {process,answers}
}

const wrappers=new Set(['run_code','ptc'])
function category(tool:ToolSegment):[string,string,string]{
  if(tool.source){const name=(tool.source.connector||tool.source.plugin||'工具').slice(0,80);return [`source:${name}`,`正在使用 ${name} 集成`,`已使用 ${name} 集成`]}
  if(['run_command','run_check'].includes(tool.tool))return ['commands','正在运行命令','运行了命令']
  if(['read_file','list_files','search_files'].includes(tool.tool))return ['files','正在读取文件','读取了文件']
  if(['apply_patch','write_file','delete_file'].includes(tool.tool))return ['edits','正在编辑文件','编辑了文件']
  if(tool.tool==='web_search')return ['web_search','正在搜索网页','搜索了网页']
  if(tool.tool==='web_fetch')return ['web_fetch','正在查看网页','查看了网页']
  if(tool.tool.startsWith('browser_'))return ['browser','正在使用浏览器','使用了浏览器']
  if(tool.tool.startsWith('computer_'))return ['computer','正在操作桌面','操作了桌面']
  if(tool.tool==='update_plan')return ['plan','正在更新计划','更新了计划']
  return ['tools','正在调用工具','调用了工具']
}
export function activitySummary(tools:ToolSegment[]){
  // PTC is an execution envelope, not another user action. Its complete input,
  // output and failures remain available in the expanded list.
  const concrete=tools.filter(tool=>!wrappers.has(tool.tool)),visible=concrete.length?concrete:tools
  const waiting=tools.some(tool=>tool.status==='waiting'),active=tools.some(tool=>tool.status==='running')
  const states=new Map<string,[string,string]>()
  for(const tool of visible){const [key,doing,done]=category(tool);states.set(key,[doing,done])}
  const failure=(tool:ToolSegment)=>tool.status==='error'||tool.status==='denied'
  const failed=visible.filter(failure).length||Number(tools.some(failure))
  const denied=visible.filter(tool=>tool.status==='denied').length||Number(tools.some(tool=>tool.status==='denied'))
  const stopped=tools.some(tool=>tool.status==='stopped')
  const current=[...visible].reverse().find(tool=>tool.status==='waiting'||tool.status==='running')??visible.at(-1)
  const text=waiting?'等待确认':active&&current?category(current)[1]:[...states.values()].map(value=>value[1]).join('，')||'调用了工具'
  return {text,failed,denied,active,waiting,stopped}
}
