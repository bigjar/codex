// Presentation fixture: synthetic streamed/saved events, never user data or a live model.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path')
const draftFixture=require('./draft-fixture.cjs')()
;(async()=>{
 const capturePort=Number(process.env.CONVERSATION_REA_CDP_PORT||0)
 if(capturePort&&(!Number.isInteger(capturePort)||capturePort<1024||capturePort>65535))throw Error('Invalid synthetic capture CDP port')
 const browser=await chromium.launch({headless:true,...(capturePort?{args:[`--remote-debugging-port=${capturePort}`,'--remote-debugging-address=127.0.0.1']}:{}),...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(12000)
  const shot=async name=>{
   if(process.env.CONVERSATION_FIDELITY_SCREENSHOT_DIR){fs.mkdirSync(process.env.CONVERSATION_FIDELITY_SCREENSHOT_DIR,{recursive:true});await page.screenshot({path:path.join(process.env.CONVERSATION_FIDELITY_SCREENSHOT_DIR,name+'.png')})}
   // Optional operator-selected passive capture window for this owned fixture.
   // No user browser/profile and no required REA dependency in default tests.
   const gate=process.env.CONVERSATION_REA_GATE_DIR
   if(gate&&capturePort&&name==='running'){
    fs.mkdirSync(gate,{recursive:true,mode:0o700});fs.writeFileSync(path.join(gate,'ready.json'),JSON.stringify({state:name,cdp_endpoint:`http://127.0.0.1:${capturePort}`,origin:new URL(page.url()).origin}),{mode:0o600})
    const end=Date.now()+40000;while(!fs.existsSync(path.join(gate,'continue'))){if(Date.now()>end)throw Error('Passive capture window expired');await new Promise(r=>setTimeout(r,200))}
   }
  }
  const events=[{kind:'note',text:'我会先核对现有项目，再整理汇报材料。\n\n完成后会检查文件是否可打开。',at_ms:0},...Array.from({length:8},(_,i)=>[{kind:'tool_call',call_id:'cmd'+i,tool:i%2?'read_file':'run_command',arguments:i%2?{path:'PRIVATE_README'}:{command:'PRIVATE_COMMAND'},at_ms:1000+i*100},{kind:'tool_result',call_id:'cmd'+i,ok:true,duration_ms:800,at_ms:1080+i*100}]).flat()]
  const answer='已生成 `湘湖一日游攻略.pptx`。\n\n包含 **10 页**行程、交通、景点和实用贴士。\n\n- 行程：上午 / 中午 / 下午 / 傍晚。\n- 文件与生成脚本均已保存。'
  const delivery={run_id:'saved-run',files:[{path:'湘湖一日游攻略.pptx',name:'湘湖一日游攻略.pptx',size:50962},{path:'make_xianghu_ppt.py',name:'make_xianghu_ppt.py',size:18700}],changes:[{path:'make_xianghu_ppt.py',kind:'created',additions:386,deletions:0,diff:'@@ -0,0 +1 @@\n+example fixture'},{path:'notes.md',kind:'modified',additions:2,deletions:1,diff:'@@ -1 +1 @@\n-old\n+new'},{path:'湘湖一日游攻略.pptx',kind:'created'},{path:'removed.txt',kind:'deleted',additions:0,deletions:3,diff:'@@ -1 +0,0 @@\n-removed'},{path:'very/long/path/用来验证窄屏文件路径不会撑出阅读列的说明.txt',kind:'created',additions:1,deletions:0,diff:'@@ -0,0 +1 @@\n+note'}]}
  const messages=[{id:1,run_id:'saved-run',role:'user',created_at:'2026-10-31T08:36:00Z',content:'帮我生成一个湘湖旅游 1 日攻略的 PPT，包含路线、交通与实用贴士。'},{id:2,run_id:'saved-run',role:'assistant',content:answer,elapsed_ms:164000,run_trace:{events},delivery}]
  await page.addInitScript(()=>{
   localStorage.setItem('agent-thread','fidelity');window.copyValues=[]
   Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>{if(window.copyShouldFail)throw Error('denied');if(window.copyShouldHold)await new Promise((resolve,reject)=>{window.rejectCopy=reject});window.copyValues.push(text)}}})
   const fetch=window.fetch;window.fetch=(input,init)=>input==='/api/runs/stream'?Promise.resolve(new Response(new ReadableStream({start(controller){window.testStream=controller}}),{headers:{'Content-Type':'application/x-ndjson','x-workbench-run-id':'live-run'}})):fetch(input,init)
  })
  await page.route('**/api/**',async route=>{
   if(await draftFixture(route))return
   const url=new URL(route.request().url());let data={}
   if(url.pathname==='/api/threads')data={threads:[{id:'fidelity',title:'湘湖一日游攻略',workspace_id:'default'}]}
   else if(url.pathname==='/api/threads/fidelity')data={thread:{id:'fidelity',title:'湘湖一日游攻略'},messages,memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[]}}
   else if(url.pathname==='/api/health')data={model:{model:'fixture',configured:true}}
   else if(url.pathname==='/api/runtime/projects')data={projects:[{id:'default',name:'test',path:'/tmp/fixture'}]}
   else if(url.pathname==='/api/runtime/options')data={workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}}
   else if(url.pathname==='/api/runtime/memories')data={memories:[]}
   else if(url.pathname==='/api/scheduled-tasks')data={tasks:[]}
   else if(url.pathname==='/api/runs')data={runs:[]}
   await route.fulfill({json:data})
  })
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
  const user=page.locator('.user-message').first(),history=page.locator('.assistant-message--history').first()
  await history.locator('.delivery-files').waitFor()
  const bounds=await page.locator('.conversation-content').boundingBox(),bubble=await user.locator('.user-message-bubble').boundingBox()
  assert.ok(Math.abs(bounds.x+bounds.width-bubble.x-bubble.width)<2,'user bubble aligns to the conversation right edge')
  assert.ok(bubble.width<=bounds.width*.7+1,'desktop user bubble respects shipped 70% cap')
  const bubbleStyle=await user.locator('.user-message-bubble').evaluate(n=>({corner:getComputedStyle(n).getPropertyValue('corner-shape'),overflow:getComputedStyle(n).overflow,wrap:getComputedStyle(n).overflowWrap,supported:CSS.supports('corner-shape','superellipse(1.5)')}))
  if(bubbleStyle.supported)assert.equal(bubbleStyle.corner,'superellipse(1.5)');assert.equal(bubbleStyle.overflow,'hidden');assert.equal(bubbleStyle.wrap,'break-word')
  const actionGap=await user.evaluate(n=>n.querySelector('.message-actions').getBoundingClientRect().top-n.querySelector('.user-message-bubble').getBoundingClientRect().bottom);assert.equal(actionGap,4)
  assert.equal(await user.locator('time').count(),1)
  assert.equal(await user.locator('.message-actions button').first().innerText(),'','actions use icons with accessible labels')
  assert.equal(await user.locator('.message-actions').evaluate(n=>getComputedStyle(n).opacity),'0')
  await user.hover();await page.getByRole('button',{name:'复制用户消息',exact:true}).click();await user.getByRole('status').getByText('已复制',{exact:true}).waitFor()
  assert.equal(await page.evaluate(()=>window.copyValues[0]),messages[0].content)
  await page.evaluate(()=>{window.copyShouldHold=true});await page.getByRole('button',{name:'复制用户消息',exact:true}).click();await page.waitForFunction(()=>!!window.rejectCopy)
  await page.evaluate(()=>{window.copyShouldHold=false});await page.getByRole('button',{name:'复制用户消息',exact:true}).click();await page.evaluate(()=>window.rejectCopy(Error('old clipboard attempt failed')));await page.evaluate(()=>new Promise(r=>requestAnimationFrame(r)));assert.equal(await user.getByRole('alert').count(),0,'a late clipboard error must not overwrite the latest successful copy')
  await page.getByRole('button',{name:'复制助手回复',exact:true}).click();assert.equal(await page.evaluate(()=>window.copyValues.at(-1)),answer)
  await page.getByRole('button',{name:'编辑并重发',exact:true}).click();await page.getByRole('dialog',{name:'编辑并重发消息'}).waitFor();await page.keyboard.press('Escape')
  await page.getByRole('button',{name:'重新生成',exact:true}).click();await page.getByRole('dialog',{name:'重新生成回复'}).waitFor();await page.keyboard.press('Escape')
  await page.evaluate(()=>{window.copyShouldFail=true});await page.getByRole('button',{name:'复制助手回复',exact:true}).click();await history.getByRole('alert').waitFor();assert.equal(await page.locator('.assistant-message--live').count(),0,'copy failure stays on its own message instead of inventing a failed turn')
  await page.reload({waitUntil:'networkidle'});await history.locator('.delivery-files').waitFor();assert.equal(await history.locator('.run-details').getAttribute('open'),null);await shot('completed')
  const changes=history.locator('.delivery-changes');assert.ok(await changes.locator('.delivery-change-file').first().isVisible());assert.equal(await changes.locator('.delivery-change-file').count(),3);assert.doesNotMatch(await changes.innerText(),/example fixture|removed.txt/);assert.match(await changes.locator(':scope > summary').innerText(),/\+389.*−4/)
  const firstChange=changes.locator('.delivery-change-file').first();assert.match(await firstChange.locator(':scope > summary').innerText(),/\+386.*−0/);await firstChange.locator(':scope > summary').press('Space');await firstChange.getByLabel('make_xianghu_ppt.py 本轮差异',{exact:true}).waitFor();await firstChange.locator(':scope > summary').press('Enter');assert.equal(await firstChange.locator('pre').isVisible(),false)
  assert.equal(await changes.locator('.delivery-change-file').nth(2).locator('.delivery-change-counts').count(),0,'binary changes do not invent line counts');await changes.getByRole('button',{name:'再显示 2 个变更文件',exact:true}).click();assert.equal(await changes.locator('.delivery-change-file').count(),5);const deleted=changes.locator('.delivery-change-file').filter({hasText:'removed.txt'});await deleted.locator(':scope > summary').click();assert.equal(await deleted.getByRole('button',{name:'打开 removed.txt',exact:true}).isDisabled(),true);await changes.getByRole('button',{name:'收起变更列表',exact:true}).click();assert.equal(await changes.locator('.delivery-change-file').count(),3);await changes.locator(':scope > summary').press('Enter')
  await page.getByRole('button',{name:'复制用户消息',exact:true}).focus();await page.waitForFunction(()=>getComputedStyle(document.querySelector('.message-actions--user')).opacity==='1');await page.keyboard.press('Space');await user.getByRole('status').waitFor()
  await history.locator('.run-details > summary').click();await history.locator('.conversation-activity > summary').click()
  const toggle=await history.locator('.run-details > summary').boundingBox(),details=await history.locator('.run-details').boundingBox();assert.ok(toggle.width<details.width/2,'elapsed control hugs its text instead of making the whole line clickable');assert.equal(await history.locator('.run-details > summary').evaluate(n=>getComputedStyle(n,'::after').pointerEvents),'none')
  const activities=history.locator('.activity-operations');assert.ok(await activities.evaluate(n=>n.clientHeight<=224&&n.scrollHeight>n.clientHeight),'grouped operations have a bounded scroll area')
  assert.doesNotMatch(await history.innerText(),/PRIVATE_COMMAND|PRIVATE_README/)
  await history.locator('.conversation-operation > summary').first().click();assert.match(await history.locator('.operation-details pre').innerText(),/PRIVATE_COMMAND/);await shot('tool-details')
  await history.locator('.conversation-operation > summary').first().press('Enter');await history.locator('.operation-details').waitFor({state:'hidden'})
  await history.locator('.run-details > summary').click()
  await page.getByLabel('描述你想完成的任务').fill('继续检查这份材料。');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.waitForFunction(()=>!!window.testStream)
  let seq=0;const emit=async values=>{await page.evaluate(batch=>window.testStream.enqueue(new TextEncoder().encode(batch.map(x=>JSON.stringify(x)).join('\n')+'\n')),values.map(x=>({run_id:'live-run',thread_id:'fidelity',seq:seq++,at_ms:seq*100,...x})));await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))))}
  const live=page.locator('.assistant-message--live')
  await emit([{kind:'assistant_message_started',item_id:'intro',phase:'commentary'},{kind:'assistant_message_delta',item_id:'intro',text:'正在检查。\n\n检查完成后会给出结论。'},{kind:'assistant_message_completed',item_id:'intro',phase:'commentary',text:'正在检查。\n\n检查完成后会给出结论。'},{kind:'tool_call',tool:'run_command',call_id:'live-command',arguments:{command:'PRIVATE_LIVE_COMMAND'}}])
  await live.getByText('正在运行命令',{exact:true}).waitFor();assert.doesNotMatch(await live.innerText(),/PRIVATE_LIVE_COMMAND/);await shot('running')
  assert.equal(await live.locator('.run-details > summary').isVisible(),false,'chat process has no collapse control before final content');await live.locator('.run-details').evaluate(n=>{n.open=false});await page.waitForFunction(()=>document.querySelector('.assistant-message--live .run-details')?.open)
  await emit([{kind:'tool_result',call_id:'live-command',ok:true},{kind:'assistant_message_started',item_id:'answer',phase:'final_answer'},{kind:'assistant_message_delta',item_id:'answer',text:'检查通过。'}]);await live.locator('.conversation-final').getByText('检查通过。',{exact:true}).waitFor();assert.equal(await live.locator('.run-details').getAttribute('open'),null)
  await live.locator('.run-details > summary').click();await live.getByText('运行了命令',{exact:true}).waitFor();await shot('manual-expanded')
  await page.evaluate(()=>{localStorage.setItem('nexus:appearance:v1',JSON.stringify({theme:'light',accent:'#5897ff',background:'',foreground:'',uiFont:'system-ui',codeFont:'ui-monospace',displayName:'fixture',companion:'off'}));window.dispatchEvent(new Event('nexus:appearance-changed'))})
  await page.waitForFunction(()=>document.documentElement.dataset.theme==='light');await live.locator('.conversation-activity > summary').click();await live.locator('.conversation-operation > summary').click();await live.locator('.operation-details pre').waitFor()
  const contrast=await live.locator('.operation-details pre').evaluate(n=>({bg:getComputedStyle(n).backgroundColor,fg:getComputedStyle(n).color}));assert.notEqual(contrast.bg,'rgb(25, 25, 25)');assert.notEqual(contrast.bg,contrast.fg);await live.locator('.operation-details pre').scrollIntoViewIfNeeded();await shot('light-details')
  await page.emulateMedia({reducedMotion:'reduce'});assert.equal(await user.locator('.message-actions').evaluate(n=>getComputedStyle(n).transitionDuration),'0s')
  await page.setViewportSize({width:390,height:844});await page.waitForFunction(()=>document.documentElement.scrollWidth<=innerWidth+1);const followup=page.getByRole('button',{name:'立即补充',exact:true});assert.ok((await followup.boundingBox()).height<=32,'narrow running controls must not become vertical text');await page.getByRole('button',{name:'停止任务',exact:true}).waitFor();await shot('narrow')
  assert.ok(await user.locator('.user-message-bubble').evaluate(n=>n.clientWidth<=n.parentElement.clientWidth*.7+1));assert.deepEqual(errors,[])
  console.log('PASS: right-aligned bubble, accessible icon actions/copy feedback/errors and retry dialogs, bounded nested operations, streaming final collapse/manual reveal, light/reduced-motion/narrow; synthetic fixture only')
 }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
