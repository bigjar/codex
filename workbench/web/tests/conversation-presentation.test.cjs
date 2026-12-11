const {test}=require('node:test'),assert=require('node:assert/strict')
const {conversationSegments}=require('../src/lib/conversation.ts')
const {conversationPresentation,activitySummary,conversationDisclosure}=require('../src/lib/conversation-presentation.ts')
test('replayed canonical activity has one final answer and one group per uninterrupted tool slice',()=>{
 const events=[
  {seq:1,kind:'assistant_message_completed',item_id:'intro',phase:'commentary',text:'先检查项目'},
  {seq:2,kind:'tool_call',call_id:'outer',tool:'run_code',arguments:{code:'PRIVATE_CODE'}},
  {seq:3,kind:'tool_call',call_id:'read',tool:'read_file',arguments:{path:'README.md'},source:{plugin:'fixture',connector:'文档',remote_tool:'read'},parent_id:'parent',batch_id:'batch'},
  {seq:3,kind:'tool_call',call_id:'read',tool:'read_file'},
  {seq:4,kind:'tool_result',call_id:'read',ok:true},
  {seq:5,kind:'tool_result',call_id:'outer',ok:true},
  {seq:6,kind:'user_input',input_id:'steer',text:'补充要求'},
  {seq:7,kind:'tool_call',call_id:'command',tool:'run_command',arguments:{command:'PRIVATE_COMMAND'}},
  {seq:8,kind:'tool_result',call_id:'command',ok:true},
  {seq:9,kind:'assistant_message_completed',item_id:'final',phase:'final_answer',text:'完成'},
 ]
 const {process,answers}=conversationPresentation(conversationSegments(events,'完成'))
 assert.deepEqual(process.map(s=>s.kind),['text','activity','input','activity'])
 assert.deepEqual(answers.map(s=>s.text),['完成'])
 assert.equal(process[1].tools.length,2)
 assert.equal(process[1].tools[1].parentId,'parent');assert.equal(process[1].tools[1].batchId,'batch')
 assert.equal(activitySummary(process[1].tools).text,'已使用 文档 集成')
 assert.equal(activitySummary(process[3].tools).text,'运行了命令')
 assert.doesNotMatch(JSON.stringify([activitySummary(process[1].tools),activitySummary(process[3].tools)]),/PRIVATE|README/)
})
test('commentary-only completion or interruption cannot invent a final answer',()=>{
 for(const events of [[{kind:'assistant_message_completed',item_id:'note',phase:'commentary',text:'准备读取'}],[{kind:'model_delta',text:'准备读取'},{kind:'error',message:'已取消'}]]){
  const result=conversationPresentation(conversationSegments(events,'',false))
  assert.equal(result.answers.length,0);assert.equal(result.process[0].text,'准备读取')
 }
})
test('work resumed after an earlier final keeps that text in the process until the new final',()=>{
 const events=[{kind:'assistant_message_completed',item_id:'old',phase:'final_answer',text:'原先结论'},{kind:'user_input',text:'继续检查'},{kind:'tool_call',call_id:'check',tool:'run_check'}]
 const running=conversationPresentation(conversationSegments(events,'',true));assert.equal(running.answers.length,0)
 const done=conversationPresentation(conversationSegments([...events,{kind:'assistant_message_completed',item_id:'new',phase:'final_answer',text:'检查后结论'}],'检查后结论'))
 assert.deepEqual(done.answers.map(s=>s.text),['检查后结论']);assert.equal(done.process[0].text,'原先结论')
})
test('legacy model deltas and the stored result deduplicate without folding away the result',()=>{
 const projected=conversationPresentation(conversationSegments([{kind:'note',text:'开始'},{kind:'model_delta',text:'结论'},{kind:'model_token',text:'结论'}],'结论'))
 assert.deepEqual(projected.answers.map(s=>s.text),['结论']);assert.deepEqual(projected.process.map(s=>s.text),['开始'])
})
test('post-answer verification notes cannot duplicate the canonical and stored final',()=>{
 const {process,answers}=conversationPresentation(conversationSegments([{kind:'assistant_message_completed',item_id:'answer',phase:'final_answer',text:'最终答复'},{kind:'note',text:'完成了额外核验'}],'最终答复'))
 assert.deepEqual(answers.map(s=>s.text),['最终答复']);assert.deepEqual(process.map(s=>s.text),['完成了额外核验'])
})
test('active/waiting and failed PTC groups stay concise without counting envelope failures twice',()=>{
 const tools=conversationSegments([{kind:'tool_call',call_id:'outer',tool:'run_code'},{kind:'tool_call',call_id:'inner',tool:'run_command',arguments:{command:'DO_NOT_SHOW'}}],'',true)
 assert.equal(activitySummary(tools).text,'正在运行命令')
 assert.equal(activitySummary(tools.map(t=>({...t,status:'waiting'}))).text,'等待确认')
 const failed=activitySummary(tools.map(t=>({...t,status:'error'})))
 assert.equal(failed.failed,1);assert.equal(failed.denied,0);assert.equal(failed.text,'运行了命令')
 const denied=activitySummary(tools.map(t=>({...t,status:'denied'})))
 assert.equal(denied.failed,1);assert.equal(denied.denied,1)
 assert.equal(activitySummary([{...tools[0],status:'error'},{...tools[1],status:'success'}]).failed,1)
 const web=conversationSegments([{kind:'tool_call',call_id:'s1',tool:'web_search'},{kind:'tool_result',call_id:'s1',ok:true},{kind:'tool_call',call_id:'f1',tool:'web_fetch'},{kind:'tool_result',call_id:'f1',ok:false,error:'403'}],'',false)
 const webSummary=activitySummary(web)
 assert.equal(webSummary.text,'搜索了网页，查看了网页')
 assert.equal(webSummary.failed,1);assert.equal(webSummary.denied,0)
})
test('chat/activity disclosure matches the replayed policy across final, cancellation and manual overrides',()=>{
 const base={hasFinalAssistantStarted:false,isTurnCancelled:false,hasRenderableAgentItems:true}
 for(const [patch,expected] of [
  [{},{shouldAllowCollapse:false,isCollapsed:false}],
  [{persistedCollapsed:true},{shouldAllowCollapse:false,isCollapsed:false}],
  [{hasFinalAssistantStarted:true},{shouldAllowCollapse:true,isCollapsed:true}],
  [{hasFinalAssistantStarted:true,persistedCollapsed:false},{shouldAllowCollapse:true,isCollapsed:false}],
  [{hasFinalAssistantStarted:true,persistedCollapsed:true,forceExpanded:true},{shouldAllowCollapse:true,isCollapsed:false}],
  [{hasFinalAssistantStarted:true,isTurnCancelled:true,persistedCollapsed:true},{shouldAllowCollapse:false,isCollapsed:false}],
  [{hasFinalAssistantStarted:true,hasRenderableAgentItems:false},{shouldAllowCollapse:false,isCollapsed:false}],
  [{hasFinalAssistantStarted:true,preventAutoCollapse:true},{shouldAllowCollapse:true,isCollapsed:false}],
  [{allowCollapseBeforeFinal:true,preventAutoCollapse:true},{shouldAllowCollapse:true,isCollapsed:false}],
  [{allowCollapseBeforeFinal:true,preventAutoCollapse:true,persistedCollapsed:true},{shouldAllowCollapse:true,isCollapsed:true}],
  [{allowCollapseBeforeFinal:true,isTurnCancelled:true},{shouldAllowCollapse:true,isCollapsed:true}],
 ])assert.deepEqual(conversationDisclosure({...base,...patch}),expected,JSON.stringify(patch))
})
test('continuing work expands a default chat even if its earlier final was manually collapsed',()=>{
 const base={hasRenderableAgentItems:true,isTurnCancelled:false,persistedCollapsed:true}
 assert.equal(conversationDisclosure({...base,hasFinalAssistantStarted:true}).isCollapsed,true)
 assert.equal(conversationDisclosure({...base,hasFinalAssistantStarted:false}).isCollapsed,false)
 assert.equal(conversationDisclosure({...base,hasFinalAssistantStarted:true}).isCollapsed,true)
})
