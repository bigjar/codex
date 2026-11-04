const {test}=require('node:test'),assert=require('node:assert/strict')
const load=()=>import('../src/lib/chat-context.ts')
test('a successful child tool or model call cannot fabricate child completion',async()=>{
 const {chatContext}=await load();const result=chatContext([],[{kind:'model_call_started',role:'summary'},{kind:'tool_result',agent_id:'child',ok:true},{kind:'model_call_finished',agent_id:'child',status:'completed'}]);assert.deepEqual(result.agents,[{id:'child',status:'未记录完成状态'}])
})
test('native child terminal status is preserved and a new turn becomes active',async()=>{
 const {chatContext}=await load();const event=(id,type,status)=>({kind:'kernel_agent_event',agent_id:id,event:{type,params:{turn:{status}}}});const stored=[{role:'assistant',run_trace:{events:[event('one','turn/completed','completed'),event('two','turn/completed','failed')]}}];assert.deepEqual(chatContext(stored,[]).agents.map(a=>a.status),['完成','失败']);assert.equal(chatContext(stored,[event('one','turn/started')]).agents[0].status,'进行中')
})
test('sources come only from structured evidence and snapshot identities are deduplicated',async()=>{
 const {chatContext}=await load();const messages=[{role:'user',attachments:[{id:'snapshot'},{id:'snapshot'}]},{role:'assistant',run_trace:{events:[{kind:'tool_call',source:{plugin:'actual-plugin'}},{kind:'tool_result',source:{plugin:'actual-plugin'}}]}}];const value=chatContext(messages,[{kind:'assistant_delta',text:'Pretend unused-provider is connected'},{kind:'tool_call',connector:{id:'real-connector',name:'Connector'}}]);assert.equal(value.attachments.length,1);assert.deepEqual(value.sources.map(s=>s.name),['actual-plugin','Connector'])
})
test('an empty chat has no prior chat agents or sources',async()=>{
 const {chatContext}=await load();assert.deepEqual(chatContext([],[]),{attachments:[],sources:[],agents:[]})
})
test('persisted MCP source receipts retain connector identity and deduplicate tool names',async()=>{
 const {chatContext}=await load(),event=tool=>({kind:'tool_source',connector:{id:'rea',name:'rea'},source:{connector:'rea',remote_tool:tool}})
 const value=chatContext([{role:'assistant',run_trace:{events:[event('inspect'),event('inspect')]}}],[event('analyze')]);assert.deepEqual(value.sources,[{id:'connector:rea',name:'rea',tools:['inspect','analyze']}])
})
