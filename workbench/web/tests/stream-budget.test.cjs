const {test}=require('node:test'),assert=require('node:assert/strict')
test('a new composer submission does not inherit the historical run duration',async()=>{
 const {streamGraphRun}=await import('../src/lib/stream.ts'),priorFetch=global.fetch;let submitted
 global.fetch=async(url,init)=>{assert.equal(url,'/api/runs/stream');submitted=JSON.parse(init.body);return new Response(JSON.stringify({kind:'run_complete',run_id:'run-fixture',seq:0,status:'completed'})+'\n',{headers:{'x-workbench-run-id':'run-fixture'}})}
 try{await streamGraphRun('new task','thread-fixture','read-only',false,'native',()=>{},undefined,{workspace_id:'default',isolation:'shared',review:false,acceptance:[],budget_seconds:1800,budget_tokens:2000});assert.equal(Object.hasOwn(submitted,'budget_seconds'),false);assert.equal(submitted.budget_tokens,2000)}finally{global.fetch=priorFetch}
})
