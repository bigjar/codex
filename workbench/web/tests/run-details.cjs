const draftFixture=require('./draft-fixture.cjs')()
const {chromium}=require('playwright');const assert=require('node:assert/strict');
const usageSamples=[
 [{usage:{input_tokens:17,output_tokens:0,prompt_tokens:99,completion_tokens:99},estimated:false},'main · 输入 17 / 输出 0 tokens'],
 [{usage:{input_tokens:35,output_tokens:12},estimated:true},'main · 输入 35 / 输出 12 tokens（含估算）'],
 [{usage:{prompt_tokens:9,completion_tokens:3,estimated_tokens:2}},'main · 输入 9 / 输出 3 / 估算 2 tokens'],
 [{usage:{output_tokens:6}},'main · 输入 未记录 / 输出 6 tokens'],
]
;(async()=>{const b=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})});try{
 const p=await b.newPage({viewport:{width:1200,height:900}});const errors=[];p.on('pageerror',e=>errors.push(String(e)))
 await p.addInitScript(()=>{localStorage.setItem('agent-thread','timing');const original=window.fetch;window.fetch=(input,init)=>{if(input==='/api/runs/stream')return Promise.resolve(new Response(new ReadableStream({start(controller){controller.enqueue(new TextEncoder().encode(JSON.stringify({kind:'note',run_id:'timing-live',thread_id:'timing',text:'实时进度说明',at_ms:0})+'\n'))}}),{headers:{'Content-Type':'application/x-ndjson','x-workbench-run-id':'timing-live'}}));return original(input,init)}})
 await p.route('**/api/**',async r=>{
 if(await draftFixture(r))return
const url=new URL(r.request().url());let data={};
 if(url.pathname==='/api/threads')data={threads:[{id:'timing',title:'用时测试',workspace_id:'default'}]};
 else if(url.pathname==='/api/threads/timing')data={thread:{id:'timing',title:'用时测试'},memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[]},messages:[{id:1,role:'assistant',content:'第一轮回答',elapsed_ms:274000,run_trace:{events:[{kind:'note',text:'先检查项目入口',at_ms:0},{kind:'tool_call',tool:'read_file',call_id:'c1',arguments:{path:'README.md'},at_ms:1000},{kind:'tool_output_delta',call_id:'c1',text:'README contents',at_ms:1200},{kind:'tool_result',call_id:'c1',ok:true,at_ms:1300},{kind:'tool_call',tool:'run_command',call_id:'legacy',summary:'printf LEGACY_COMMAND_ONLY',at_ms:1400},{kind:'tool_result',call_id:'legacy',ok:true,at_ms:1500},{kind:'assistant_message_completed',agent_id:'child',source_run_id:'child-run',item_id:'child-note',phase:'commentary',text:'子任务诊断说明',at_ms:1600},{kind:'tool_call',agent_id:'child',source_run_id:'child-run',tool:'read_file',call_id:'child-read',arguments:{path:'child.txt'},at_ms:1700},{kind:'tool_output_delta',agent_id:'child',source_run_id:'child-run',call_id:'child-read',text:'CHILD_RAW_OUTPUT',at_ms:1800},{kind:'tool_result',agent_id:'child',source_run_id:'child-run',call_id:'child-read',ok:true,at_ms:1900}]}},{id:2,role:'assistant',content:'第二轮回答',elapsed_ms:900,run_trace:{events:[{kind:'note',text:'仅属于第二轮',at_ms:0}]}},{id:3,role:'assistant',content:'旧记录回答'}]};
 else if(url.pathname==='/api/health')data={model:{model:'fixture',configured:true}};
 else if(url.pathname==='/api/runtime/projects')data={projects:[{id:'default',name:'fixture',path:'/tmp/fixture'}]};
 else if(url.pathname==='/api/runtime/options')data={workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}};
 else if(url.pathname==='/api/runtime/memories')data={memories:[]};else if(url.pathname==='/api/scheduled-tasks')data={tasks:[]};else if(url.pathname==='/api/runs')data={runs:[]};
 if(url.pathname==='/api/threads/timing'){
   data.messages[0].run_trace.events.push(...usageSamples.map(([fields],index)=>({kind:'model_usage',at_ms:2000+index,...fields})))
 }
 await r.fulfill({json:data})})
 await p.goto(process.env.TEST_BASE_URL||'http://127.0.0.1:5174/',{waitUntil:'networkidle'});
 const first=p.locator('.assistant-message--history').nth(0);const second=p.locator('.assistant-message--history').nth(1)
 await first.locator('.run-details > summary').waitFor();assert.equal(await first.locator('.run-details > summary').innerText(),'用时 4 分钟 34 秒');assert.equal(await second.locator('.run-details > summary').innerText(),'用时 不到 1 秒');assert.equal(await p.locator('.assistant-message--history').nth(2).locator('.run-details > summary').innerText(),'用时 未记录');
 assert.equal(await first.getByRole('region',{name:'本轮运行详情'}).isVisible(),false);await first.locator('.run-details > summary').click();await first.getByRole('region',{name:'本轮运行详情'}).getByText('先检查项目入口',{exact:true}).waitFor();assert.equal(await first.getByText('仅属于第二轮',{exact:true}).count(),0);await first.locator('.conversation-activity > summary').click();await first.getByText('读取文件',{exact:true}).click();assert.match(await first.locator('.operation-details pre').innerText(),/README contents/);assert.doesNotMatch(await first.innerText(),/LEGACY_COMMAND_ONLY|子任务诊断说明|CHILD_RAW_OUTPUT/);await first.getByText('执行命令',{exact:true}).click();assert.match(await first.locator('[data-call-id="tool::legacy"] pre').innerText(),/原始摘要（完整参数未记录）[\s\S]*LEGACY_COMMAND_ONLY/);await first.locator('.run-diagnostics > summary').click();await first.locator('.run-diagnostics').getByText('子任务诊断说明',{exact:true}).waitFor();assert.equal(await first.locator('.run-diagnostics').getByText('先检查项目入口',{exact:true}).count(),0);await first.locator('.run-diagnostics').getByText('调用工具 · read_file',{exact:true}).click();assert.match(await first.locator('.run-diagnostics pre:visible').innerText(),/CHILD_RAW_OUTPUT/);if(process.env.SCREENSHOT_PATH)await p.screenshot({path:process.env.SCREENSHOT_PATH});await first.locator('.run-details > summary').click();assert.equal(await first.getByRole('region',{name:'本轮运行详情'}).isVisible(),false);
 await p.reload({waitUntil:'networkidle'});assert.equal(await first.locator('.run-details > summary').innerText(),'用时 4 分钟 34 秒');
 await first.locator('.run-details > summary').click()
 const diagnostics=first.locator('.run-diagnostics')
 await diagnostics.locator(':scope > summary').click()
 for(const [,label] of usageSamples)await diagnostics.getByText(label,{exact:true}).waitFor({timeout:3000})
 await p.getByLabel('描述你想完成的任务').fill('live timing');await p.getByRole('button',{name:'发送任务',exact:true}).click();const live=p.locator('.assistant-message--live .run-details');await live.waitFor();
 const timer=live.getByRole('timer');await timer.waitFor({state:'visible'});
 await p.waitForFunction(()=>/^已处理 [1-9]/.test(document.querySelector('.assistant-message--live [role=timer]')?.textContent||''));
 const firstTick=await timer.innerText();
 await p.waitForFunction(previous=>{const current=document.querySelector('.assistant-message--live [role=timer]')?.textContent;return current?.startsWith('已处理 ')&&current!==previous},firstTick);
 await live.getByText('实时进度说明',{exact:true}).waitFor();assert.notEqual(await live.getAttribute('open'),null);assert.equal(await live.locator(':scope > summary').isVisible(),false,'running chat does not offer a premature collapse control');await live.evaluate(n=>{n.open=false});await p.waitForFunction(()=>document.querySelector('.assistant-message--live .run-details')?.open);await live.getByText('实时进度说明',{exact:true}).waitFor();
 await p.setViewportSize({width:390,height:844});assert.equal(await p.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false);assert.deepEqual(errors,[]);console.log('PASS: saved duration, per-turn details/output, collapse/reload, legacy fallback, live timer and mobile width')
}finally{await b.close()}})().catch(e=>{console.error(e);process.exitCode=1})
