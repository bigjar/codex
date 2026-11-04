const {newProjectless,openSettingsSection}=require('./ui-navigation.cjs')
const {openModelSettings}=require('./ui-navigation.cjs')
// Actual Rust API and UI; temporary harness only, no paid model or physical device.
const {chromium}=require('playwright'),assert=require('node:assert/strict')
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use tests/run.cjs local-completion')
 const base=process.env.TEST_BASE_URL,api=async(path,method='GET',body)=>{const r=await fetch(base+'/api/'+path,{method,headers:{'content-type':'application/json'},body:body?JSON.stringify(body):undefined});const v=await r.json();assert.equal(r.ok,true,JSON.stringify(v));return v}
 const original=await api('model-settings'),browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(20000)
  await page.goto(base,{waitUntil:'networkidle'});await newProjectless(page);await page.getByLabel('描述你想完成的任务').waitFor();await page.waitForFunction(()=>document.querySelector('.composer-context')?.textContent.includes('无项目'))
  const privateProject=await page.evaluate(()=>localStorage.getItem('agent-project')),privateThread=await page.evaluate(()=>localStorage.getItem('agent-thread'));assert.notEqual(privateProject,'default');assert.ok(privateThread)
  const project=(await api('runtime/projects')).projects.find(p=>p.id===privateProject);assert.equal(project.projectless,true);assert.match(project.path,/worktrees\/projectless\//)
  await openModelSettings(page);await page.getByText('同一供应商的模型目录',{exact:true}).click();await page.getByRole('button',{name:'添加模型',exact:true}).click();await page.getByLabel('附加模型 1',{exact:true}).fill('fixture-fast');await page.getByLabel('允许子智能体选择目录中的模型及推理强度').check();await page.getByRole('button',{name:'保存并使用',exact:true}).click();await page.getByRole('dialog',{name:'模型提供商'}).waitFor({state:'hidden'})
  await page.getByRole('button',{name:/^选择模型：/}).click();await page.getByRole('menuitemradio',{name:'fixture-fast',exact:true}).click();await page.getByLabel('描述你想完成的任务').fill('完成本地功能验证');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'});await page.locator('.assistant-message .result-text').waitFor()
  const detail=await api('threads/'+privateThread),run=await api('runs/'+detail.messages.find(m=>m.role==='user').run_id);assert.equal(run.request.workspace_id,privateProject);assert.equal(run.request.model,'fixture-fast');const events=await(await fetch(base+'/api/runs/'+run.id+'/events?after=-1')).text();assert.ok(events.includes('fixture-fast'))
  const activity=await api('runtime/activity');assert.ok(activity.runs>=1);assert.ok(activity.tokens>0)
  await api('composer-predictions','PUT',{enabled:true,reviewed:true});await page.reload({waitUntil:'networkidle'});const input=page.getByLabel('描述你想完成的任务');await input.focus();await page.getByRole('button',{name:/^Tab 接受草稿：/}).waitFor();const beforeRuns=(await api('runs?thread_id='+privateThread)).runs.length;await input.press('Tab');assert.ok((await input.inputValue()).length>0);assert.equal((await api('runs?thread_id='+privateThread)).runs.length,beforeRuns)
  await page.getByRole('button',{name:'打开个人资料菜单',exact:true}).click();await page.getByRole('menuitem',{name:'设置',exact:true}).click();await openSettingsSection(page,'外观');await page.getByLabel('界面主题').selectOption('light');assert.equal(await page.locator('html').getAttribute('data-theme'),'light');await page.getByLabel('本地显示名称').fill('本地验收用户');await page.reload({waitUntil:'networkidle'});assert.equal(await page.getByLabel('界面主题').inputValue(),'light');assert.equal(await page.getByLabel('本地显示名称').inputValue(),'本地验收用户')
  await page.getByLabel('桌面伴侣',{exact:true}).selectOption('mini');await page.getByRole('complementary',{name:'本地桌面伴侣'}).waitFor();await page.getByLabel('桌面伴侣',{exact:true}).selectOption('off');await page.getByRole('complementary',{name:'本地桌面伴侣'}).waitFor({state:'hidden'});assert.deepEqual(errors,[])
  console.log('PASS: private projectless scope, model variants in real run/gateway evidence, local usage, opt-in prediction Tab draft without send, theme/profile persistence and optional local companion')
 }finally{await api('composer-predictions','PUT',{enabled:false});await api('model-settings','PUT',original);await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
