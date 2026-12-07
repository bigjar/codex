const {useNativeTools}=require('./ui-navigation.cjs')
const {openContent,waitProject}=require('./ui-navigation.cjs')
// Real host/kernel + controlled local model. No external model or user workspace.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path')
;(async()=>{
 if(!process.env.TEST_BASE_URL||!process.env.TEST_MODEL_URL)throw Error('Use isolated run.cjs')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'interactive-ui-'));fs.writeFileSync(path.join(root,'sample.txt'),'fixture')
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[],posts=[],follows=[];page.setDefaultTimeout(20000);page.on('pageerror',error=>{errors.push(String(error));console.error(error)})
  page.on('request',request=>{if(request.url().endsWith('/api/runs/stream'))posts.push(request.postDataJSON());if(/\/api\/runs\/[^/]+\/events/.test(request.url()))follows.push(request.url())})
  await page.addInitScript(()=>{const original=window.fetch;let dropped=false;window.fetch=async(input,init)=>{const response=await original(input,init);if(input!=='/api/runs/stream'||dropped||!response.ok)return response;dropped=true;const reader=response.body.getReader();return new Response(new ReadableStream({async start(controller){const chunk=await reader.read();controller.enqueue(chunk.value);setTimeout(()=>{controller.error(Error('fixture connection drop'));void reader.cancel()},30)}}),{status:response.status,headers:response.headers})}})
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(page,path.basename(root))
  const native=async()=>{await useNativeTools(page)}
  const readonly=async()=>{await page.getByRole('button',{name:'权限：请求批准',exact:true}).click();const saved=page.waitForResponse(r=>r.url().endsWith('/permissions')&&r.request().method()==='PATCH');await page.getByRole('menuitemradio').filter({hasText:'只读'}).click();assert.equal((await saved).status(),200)}
  await native();await readonly();await page.getByLabel('描述你想完成的任务').fill('TASK_A');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByRole('button',{name:'停止任务',exact:true}).waitFor()
  for(let attempt=0;attempt<100;attempt++){const status=await fetch(process.env.TEST_MODEL_URL+'/__fixture/status').then(r=>r.json());if(status.held)break;await new Promise(resolve=>setTimeout(resolve,30))}
  const a=await page.evaluate(()=>localStorage.getItem('agent-thread'))
  await page.getByLabel('描述你想完成的任务').fill('修正要求 ALPHA');await page.getByRole('button',{name:'立即补充',exact:true}).click();await page.locator('.running-user-input').getByText('修正要求 ALPHA',{exact:true}).waitFor()
  for(const text of ['QUEUE_ONE','QUEUE_TWO','QUEUE_DELETE']){await page.getByLabel('描述你想完成的任务').fill(text);await page.getByRole('button',{name:'加入消息队列',exact:true}).click();await page.getByRole('region',{name:'消息队列'}).getByText(text,{exact:true}).waitFor()}
  const queue=page.getByRole('region',{name:'消息队列'}),row=text=>queue.locator('article').filter({has:page.getByText(text,{exact:true})})
  await row('QUEUE_ONE').getByRole('button',{name:'编辑',exact:true}).click();await page.getByLabel('编辑排队消息').fill('QUEUE_EDITED');await queue.getByRole('button',{name:'保存消息',exact:true}).click();await queue.getByText('QUEUE_EDITED',{exact:true}).waitFor()
  const changed=page.waitForResponse(response=>response.url().endsWith('/inputs/reorder'));await row('QUEUE_TWO').getByRole('button',{name:'上移',exact:true}).click();const reordering=await changed;assert.equal(reordering.status(),200);await page.waitForFunction(()=>document.querySelector('.message-queue article p')?.textContent==='QUEUE_TWO')
  await row('QUEUE_DELETE').getByRole('button',{name:'删除',exact:true}).click();await queue.getByText('QUEUE_DELETE',{exact:true}).waitFor({state:'hidden'})
  await page.getByRole('button',{name:'新聊天',exact:true}).click();await native();await page.getByRole('button',{name:'权限：只读',exact:true}).waitFor();await page.getByLabel('描述你想完成的任务').fill('TASK_B');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.locator('.result-text').getByText('任务B完成',{exact:true}).waitFor()
  const b=await page.evaluate(()=>localStorage.getItem('agent-thread'));assert.notEqual(a,b)
  await page.getByRole('button',{name:'TASK_A',exact:true}).click();await page.getByRole('button',{name:'停止任务',exact:true}).waitFor();await page.locator('.running-user-input').getByText('修正要求 ALPHA',{exact:true}).waitFor();assert.equal(await page.locator('.result-text').getByText('任务B完成',{exact:true}).count(),0)
  await page.reload({waitUntil:'domcontentloaded'});await page.getByRole('button',{name:'停止任务',exact:true}).waitFor();await page.locator('.running-user-input').getByText('修正要求 ALPHA',{exact:true}).waitFor();assert.equal(await page.locator('.running-user-input').count(),1)
  await fetch(process.env.TEST_MODEL_URL+'/__fixture/release',{method:'POST'});await page.locator('.result-text').getByText('队列完成 QUEUE_EDITED',{exact:true}).waitFor()
  const detail=await fetch(process.env.TEST_BASE_URL+'/api/threads/'+a).then(r=>r.json());assert.deepEqual(detail.messages.filter(m=>m.role==='user').map(m=>m.content),['TASK_A','QUEUE_TWO','QUEUE_EDITED'])
  assert.equal(posts.find(p=>p.prompt==='TASK_B').permission_mode,'read-only');assert.equal(posts.filter(p=>p.prompt==='TASK_A').length,1);assert.ok(follows.some(url=>Number(new URL(url).searchParams.get('after'))>=0),'automatic resume uses a seq cursor')
  await page.getByLabel('描述你想完成的任务').fill('持久输入草稿 A');await page.locator('.composer .draft-status').getByText('草稿已保存',{exact:true}).waitFor()
  await page.getByRole('button',{name:'TASK_B',exact:true}).click();await page.getByLabel('描述你想完成的任务').fill('独立草稿 B');await page.locator('.composer .draft-status').getByText('草稿已保存',{exact:true}).waitFor()
  await page.getByRole('button',{name:'TASK_A',exact:true}).click();await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value==='持久输入草稿 A')
  await openContent(page,'文件');await page.locator('.explorer-entry').filter({hasText:'sample.txt'}).click();await page.getByRole('textbox',{name:'编辑文件 sample.txt'}).click();await page.keyboard.press('ControlOrMeta+End');await page.keyboard.type(' 持久文件草稿');await page.locator('.editor-area .draft-status').getByText('草稿已保存',{exact:true}).waitFor()
  page.once('dialog',dialog=>dialog.accept());await page.reload({waitUntil:'domcontentloaded'});await openContent(page,'文件');await page.getByRole('textbox',{name:'编辑文件 sample.txt'}).waitFor();assert.match(await page.getByRole('textbox',{name:'编辑文件 sample.txt'}).innerText(),/持久文件草稿/);assert.equal(fs.readFileSync(path.join(root,'sample.txt'),'utf8'),'fixture')
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'interactive-tasks.png')})
  assert.deepEqual(errors,[]);console.log('PASS: inherited project readonly, native steering/queue edit/reorder/delete, parallel chat switching, automatic seq reconnect/refresh, persisted isolated composer/file drafts and no repeated start')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(error=>{console.error(error);process.exitCode=1})
