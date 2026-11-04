const {openUtility}=require('./ui-navigation.cjs')
// UI contract only; workflows::stream_handoff... exercises two real hosts,
// >17MB Git data, three roots, submodule, hashes and cold missing-chunk resume.
const {chromium}=require('playwright'),assert=require('node:assert/strict')
;(async()=>{
 const base=process.env.TEST_BASE_URL;if(!base)throw Error('Use tests/run.cjs remote-handoff-stream')
 const apiTrace=[],consoleErrors=[];let diagnosticPage
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[],writes=[],host='aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',connection={profile_id:'stream-peer',host_id:host,generation:'remote-session-'+'a'.repeat(32),origin:'http://synthetic.invalid'};page.on('pageerror',e=>errors.push(String(e)))
  diagnosticPage=page;page.on('console',message=>{if(message.type()==='error')consoleErrors.push(message.text())});page.on('requestfailed',request=>{if(request.url().includes('/api/'))apiTrace.push({failed:request.url(),reason:request.failure()?.errorText})})
  page.setDefaultTimeout(15000)
  let operation=null,executes=0
  await page.route('**/api/remote-hosts**',route=>{apiTrace.push({mock:'hosts',url:route.request().url(),method:route.request().method(),generation:connection.generation});return route.fulfill({json:{profiles:[{id:'stream-peer',name:'Synthetic stream SSH',transport:'ssh',expected_host_id:host,connection}],nested_connections:[],revision:'fixture'}})})
  await page.route('**/remote-handoff**',async route=>{
   const req=route.request(),suffix=new URL(req.url()).pathname.split('/remote-handoff')[1],body=req.method()==='GET'?null:req.postDataJSON();apiTrace.push({mock:'handoff',url:req.url(),method:req.method(),suffix});let value
   if(suffix==='')value={operations:[]}
   else if(suffix==='/stream')value={operations:operation?[operation]:[]}
   else if(suffix==='/stream/capabilities')value={protocol:2,projects:[{id:'default',name:'Target parent',path:'/target'}]}
   else{writes.push({suffix,body});if(suffix.endsWith('/preview')){operation={id:body.operation_id,status:'prepared',digest:'reviewed-content',request:body,target_preview:{root:'/target/new/roots/primary',head:'123',message_count:3,total_bytes:19200222,chunk_bytes:1000000,roots:[{id:'primary',source:'/source/main',target:'/target/new/roots/primary',kind:'git',submodules:1},{id:'docs',source:'/source/docs',target:'/target/new/roots/docs',kind:'directory',submodules:0}],effect:'Explicit new-root grant'}};value=operation}
    else if(suffix.endsWith('/execute')){assert.equal(body.reviewed,true);assert.equal(body.digest,'reviewed-content');executes++;operation={...operation,status:'paused',phase:'uploading',chunks_sent:1};connection.generation='remote-session-'+'b'.repeat(32);value=operation}
    else if(suffix.endsWith('/resume')){assert.equal(body.reviewed,true);assert.equal(body.generation,connection.generation);assert.equal(body.operation_id,operation.id);operation={...operation,status:'completed',result:{thread_id:'received',project_id:'received-project',root:'/target/new/roots/primary',host_id:host}};value=operation}
    else throw Error('Unexpected stream UI request '+suffix)}await route.fulfill({json:value})
  })
  await page.goto(base,{waitUntil:'networkidle'});await page.getByLabel('描述你想完成的任务').fill('STREAM_UI_BINDING');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.waitForFunction(async()=>{const {runs}=await(await fetch('/api/runs')).json();return runs.some(run=>run.request?.prompt==='STREAM_UI_BINDING'&&run.status==='completed')},{},{timeout:15000});const panel=page.locator('details.session-workflows').filter({has:page.locator('summary').getByText('交接到 SSH／远程主机',{exact:true})});await openUtility(page,'远程交接');await page.waitForFunction(()=>{const field=document.querySelector('[aria-label="交接目标主机"]')?.closest('fieldset');return field&&!field.disabled});
  // Opening a native details element schedules toggle separately from click.
  // Use the visible refresh action after its run gate is enabled, so this UI
  // contract does not depend on the toggle landing during native-run teardown.
  await panel.getByRole('button',{name:'刷新交接回执',exact:true}).click();await panel.getByLabel('交接目标主机').selectOption('stream-peer');await panel.getByRole('button',{name:'预览跨主机交接',exact:true}).click();const preview=panel.getByLabel('跨主机交接预览');await preview.getByText('/source/docs',{exact:false}).waitFor();assert.equal(await panel.getByRole('button',{name:'确认跨主机交接',exact:true}).isDisabled(),true);assert.equal(executes,0);await panel.getByLabel('已核对目标主机、历史、所有目录映射及新根读写授权',{exact:true}).check();await panel.getByRole('button',{name:'确认跨主机交接',exact:true}).click();const resume=panel.getByRole('button',{name:'续传原交接',exact:true});await resume.waitFor();assert.equal(await resume.isDisabled(),true);await panel.getByLabel('已核对原目标与目录映射，仅续传缺少的数据块',{exact:true}).check();await resume.click();await panel.getByRole('button',{name:'打开远端结果聊天',exact:true}).waitFor();assert.equal(executes,1);assert.equal(writes.filter(w=>w.suffix.endsWith('/resume')).length,1);assert.deepEqual(errors,[]);console.log('PASS: reviewed multi-root mappings/new-root grants, bounded chunk metadata, paused same-operation resume with fresh generation and no duplicate execute (UI contract; real large transfer in Rust)')
 }catch(error){
  const state=await diagnosticPage?.evaluate(()=>{const panel=document.querySelector('[aria-label="交接目标主机"]')?.closest('details');return {thread:localStorage.getItem('agent-thread'),open:panel?.open,disabled:panel?.querySelector('fieldset')?.disabled,options:[...(panel?.querySelector('select')?.options||[])].map(option=>({value:option.value,text:option.textContent})),alerts:[...(panel?.querySelectorAll('[role="alert"]')||[])].map(el=>el.textContent),text:panel?.textContent}}).catch(()=>null)
  console.error('STREAM_UI_DIAGNOSTIC',JSON.stringify({apiTrace,consoleErrors,state}));throw error
 }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
