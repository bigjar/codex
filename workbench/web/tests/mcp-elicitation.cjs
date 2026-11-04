const {useNativeTools}=require('./ui-navigation.cjs')
// Real Rust host, official supervised kernel, real MCP HTTP and local fake model.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),{spawn}=require('node:child_process'),path=require('node:path'),{once}=require('node:events')
;(async()=>{
 const child=spawn(process.execPath,[path.resolve(__dirname,'../../../codex-rs/workbench/tests/fixtures/mcp_elicitation.cjs'),'--http'],{stdio:['ignore','pipe','inherit']})
 const url=await new Promise(resolve=>child.stdout.once('data',b=>resolve(String(b).trim()))),base=process.env.TEST_BASE_URL
 const api=async(route,method='GET',body)=>{const r=await fetch(`${base}/api/${route}`,{method,...(body?{headers:{'content-type':'application/json'},body:JSON.stringify(body)}:{})});const v=await r.json();assert.ok(r.ok,JSON.stringify(v));return v}
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const plugin=await api('integrations/plugins/mcp','POST',{name:'表单验证服务',url,transport:'http'});assert.equal(plugin.connection.connected,true)
  const p=await browser.newPage({viewport:{width:1280,height:900}}),errors=[];p.setDefaultTimeout(20000);p.on('pageerror',e=>errors.push(String(e)))
  await p.goto(base,{waitUntil:'networkidle'})
  async function start(label){const expand=p.getByRole('button',{name:'显示侧边栏',exact:true});if(await expand.count())await expand.click();await p.getByRole('button',{name:'新聊天',exact:true}).click();await useNativeTools(p);await p.getByLabel('描述你想完成的任务').fill('MCP_ELICITATION_TEST '+label);await p.getByRole('button',{name:'发送任务',exact:true}).click();await p.getByRole('button',{name:'批准一次',exact:true}).click();await p.locator('.mcp-elicitation-card').waitFor();const tid=await p.evaluate(()=>localStorage.getItem('agent-thread'));const detail=await api('threads/'+tid);const rid=detail.active_run.id;return {tid,rid,record:(await api('runs/'+rid)).interactions.find(i=>i.kind==='mcp_elicitation')}}
  const first=await start('FORM'),card=p.locator('.mcp-elicitation-card')
  assert.equal(await card.getByRole('button',{name:'提交表单',exact:true}).isEnabled(),false)
  await card.getByLabel('姓名',{exact:true}).fill('恢复草稿');await card.getByLabel('数量',{exact:true}).fill('0');await card.getByLabel('确认',{exact:true}).selectOption('false');await card.getByLabel('标签：选项 B',{exact:true}).check()
  await card.getByRole('status').getByText('表单草稿已保存',{exact:true}).waitFor()
  const scope={run_id:first.rid,thread_id:first.tid},id=first.record.id
  const invalid=await fetch(`${base}/api/elicitations/${id}`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({...scope,action:'accept',content:{name:'x'}})});assert.equal(invalid.status,400)
  await p.reload({waitUntil:'domcontentloaded'});await card.waitFor();assert.equal((await api('runs/'+first.rid)).interactions[0].id,id);assert.equal(await card.getByLabel('姓名',{exact:true}).inputValue(),'恢复草稿');assert.equal(await card.getByLabel('数量',{exact:true}).inputValue(),'0');assert.equal(await card.getByLabel('确认',{exact:true}).inputValue(),'false');assert.equal(await card.getByLabel('标签：选项 B',{exact:true}).isChecked(),true)
  // Refresh in the debounce window: tab-local draft bridges the pending PATCH.
  await card.getByLabel('姓名',{exact:true}).fill('立即刷新草稿');await p.reload({waitUntil:'domcontentloaded'});await card.waitFor();assert.equal(await card.getByLabel('姓名',{exact:true}).inputValue(),'立即刷新草稿')
  // The server has saved PATCH 1 but its acknowledgement is lost during refresh.
  let heldPatch=false
  const delayAck=async route=>{if(route.request().method()!=='PATCH'){await route.continue();return}const response=await route.fetch();heldPatch=true;await new Promise(resolve=>setTimeout(resolve,1000));try{await route.fulfill({response})}catch{}}
  await p.route('**/api/elicitations/'+id,delayAck)
  await card.getByLabel('姓名',{exact:true}).fill('等待确认的草稿');for(let i=0;i<100&&!heldPatch;i++)await p.waitForTimeout(10);assert.equal(heldPatch,true)
  await card.getByLabel('姓名',{exact:true}).fill('立即刷新草稿');await p.reload({waitUntil:'domcontentloaded'});await p.unroute('**/api/elicitations/'+id,delayAck);await card.waitFor();assert.equal(await card.getByLabel('姓名',{exact:true}).inputValue(),'立即刷新草稿')
  await p.setViewportSize({width:390,height:844});assert.ok(await card.evaluate(e=>e.getBoundingClientRect().right<=window.innerWidth+1));assert.ok(await card.getByRole('button',{name:'提交表单',exact:true}).evaluate(e=>{const r=e.getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight}));await p.setViewportSize({width:1280,height:900})
  await p.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
  if(process.env.TEST_ARTIFACTS){await p.screenshot({path:path.join(process.env.TEST_ARTIFACTS,'mcp-form-restored.png'),fullPage:true})}
  let invalidSent=false
  const invalidReply=async route=>{const request=route.request();if(request.method()!=='POST'||invalidSent){await route.continue();return}invalidSent=true;const body=request.postDataJSON();body.content.count='invalid';await route.continue({postData:JSON.stringify(body)})}
  await p.route('**/api/elicitations/'+id,invalidReply)
  await card.getByRole('button',{name:'提交表单',exact:true}).click();await card.getByRole('alert').filter({hasText:'请完整填写表单并检查字段格式'}).waitFor();await p.unroute('**/api/elicitations/'+id,invalidReply)
  await card.getByRole('button',{name:'提交表单',exact:true}).click();await card.waitFor({state:'hidden'});await p.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
  const wire=await fetch(url.replace('/mcp','/__state')).then(r=>r.json());assert.deepEqual(wire.replies[0].content,{name:'立即刷新草稿',count:0,confirm:false,tags:['b']});assert.equal(wire.calls.length,1)
  await api(`elicitations/${id}`,'POST',{...scope,action:'accept',content:wire.replies[0].content})
  const cancelled=await start('CANCEL');await card.getByRole('button',{name:'取消请求',exact:true}).click();await p.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'});assert.equal((await api(`elicitations/${cancelled.record.id}?run_id=${cancelled.rid}&thread_id=${cancelled.tid}`)).response.action,'cancel')
  await start('URL');assert.equal(await card.getByRole('link').getAttribute('href'),'https://example.invalid/fixture');await card.getByRole('button',{name:'拒绝提供',exact:true}).click();await p.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
  const stopped=await start('STOP');await p.getByRole('button',{name:'停止任务',exact:true}).click();await card.waitFor({state:'hidden'});await p.reload({waitUntil:'domcontentloaded'});assert.equal(await card.count(),0);const closed=await api(`elicitations/${stopped.record.id}?run_id=${stopped.rid}&thread_id=${stopped.tid}`);assert.equal(closed.status,'interrupted')
  const state=await fetch(url.replace('/mcp','/__state')).then(r=>r.json());assert.equal(state.calls.length,4);assert.equal(state.replies[1].action,'cancel');assert.equal(state.replies[2].action,'decline');assert.deepEqual(errors,[])
  await api('integrations/plugins/'+plugin.id,'DELETE')
  console.log('PASS: real MCP form/approval separation, typed replies, durable and immediate-refresh drafts, cancel/decline/URL, run cancellation and no replay')
 }finally{await browser.close();child.kill();await once(child,'exit')}
})().catch(e=>{console.error(e);process.exitCode=1})
