const {openUtility}=require('./ui-navigation.cjs')
const {chromium}=require('playwright')
const assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{execFileSync}=require('node:child_process')
const {waitProject}=require('./ui-navigation.cjs')
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use the isolated fixed-model browser fixture')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'session-workflow-'))
 const git=args=>execFileSync('git',['-c','core.hooksPath=/dev/null',...args],{cwd:root,stdio:'pipe'})
 git(['init']);fs.writeFileSync(path.join(root,'sample.txt'),'committed');git(['add','sample.txt']);git(['-c','user.name=Fixture','-c','user.email=fixture@example.test','commit','-m','base'])
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 const api=async(route,init)=>{const r=await fetch(`${process.env.TEST_BASE_URL}/api/${route}`,init);const data=await r.json();assert.equal(r.ok,true,JSON.stringify(data));return data}
 try{
  const p=await browser.newPage({viewport:{width:1280,height:900}}),errors=[];p.on('pageerror',e=>errors.push(String(e)))
  await p.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await p.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(p,root);await p.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(p,path.basename(root))
  for(const [index,prompt] of ['工作流UI第一轮','工作流UI第二轮'].entries()){
   await p.getByLabel('描述你想完成的任务').fill(prompt);await p.getByRole('button',{name:'发送任务',exact:true}).click();await p.waitForFunction(n=>document.querySelectorAll('.result-text').length===n,index+1)
   // Live text can precede the durable terminal transaction used as the fork baseline.
   await p.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
  }
  const source=await p.evaluate(()=>localStorage.getItem('agent-thread')),detail=await api(`threads/${source}`),project=detail.thread.workspace_id,second=detail.messages.findLast(m=>m.role==='user').run_id
  // Older saved run options may serialize the default shared isolation as empty.
  // Keep the real native mutation; emulate only that legacy GET response shape.
  const legacyRoute=`**/api/threads/${source}`
  await p.route(legacyRoute,async route=>{const response=await route.fetch(),value=await response.json();value.run_options.isolation='';await route.fulfill({response,json:value})})
  await p.reload({waitUntil:'networkidle'});await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===2)
  const workflow=p.locator('details.session-workflows:has(select[aria-label="会话开发操作"])')
  const open=async()=>{await openUtility(p,'会话操作');await p.getByLabel('会话开发操作').waitFor()}
  const confirm=async()=>{await p.getByRole('button',{name:'预览会话操作',exact:true}).click();await p.getByLabel('会话操作预览').waitFor();assert.equal(await p.getByRole('button',{name:'确认执行会话操作',exact:true}).isEnabled(),false);await p.getByLabel('确认会话操作影响').check();await p.getByRole('button',{name:'确认执行会话操作',exact:true}).click()}
  const closeTerminals=async()=>{const prefix=`runtime/projects/${project}/dev/terminals`,q=`?thread_id=${source}`,list=await api(prefix+q);for(const terminal of list.terminals)await api(`${prefix}/${terminal.id}${q}`,{method:'DELETE',headers:{'content-type':'application/json'},body:JSON.stringify({root:list.root})})}
  await closeTerminals();await open();await confirm();await p.waitForFunction(id=>localStorage.getItem('agent-thread')!==id,source);await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===2);assert.equal(await p.locator('.result-text').count(),2)
  await p.unroute(legacyRoute)
  const fork=await p.evaluate(()=>localStorage.getItem('agent-thread'));assert.notEqual(fork,source);assert.deepEqual((await api(`threads/${fork}`)).messages,detail.messages)
  await p.reload({waitUntil:'networkidle'});await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===2)
  await p.locator('.thread-list .thread-row').getByText('工作流UI第一轮',{exact:true}).click();await p.waitForFunction(id=>localStorage.getItem('agent-thread')===id,source)
  await open();await p.getByLabel('会话开发操作').selectOption('revert');await p.getByLabel('会话历史边界').selectOption(second);await confirm();await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===1)
  assert.equal((await api(`threads/${source}`)).messages.length,2);assert.equal((await api(`runs/${second}`)).id,second)
  await p.reload({waitUntil:'networkidle'});await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===1)
  fs.writeFileSync(path.join(root,'sample.txt'),'staged source');git(['add','sample.txt']);const staged=git(['diff','--cached']).toString();fs.writeFileSync(path.join(root,'sample.txt'),'uncommitted source');fs.writeFileSync(path.join(root,'new.txt'),'new evidence')
  await closeTerminals();await open();await p.getByLabel('会话开发操作').selectOption('handoff');await confirm()
  await p.waitForFunction(()=>document.querySelector('dialog.workspace-utilities')&&!document.querySelector('dialog.workspace-utilities').open)
  const moved=await api(`threads/${source}`);assert.equal(moved.run_options.isolation,'worktree');const checkout=moved.run_options.workspace;assert.equal(fs.readFileSync(path.join(checkout,'sample.txt'),'utf8'),'uncommitted source');assert.equal(fs.readFileSync(path.join(checkout,'new.txt'),'utf8'),'new evidence');assert.equal(fs.readFileSync(path.join(root,'sample.txt'),'utf8'),'committed');assert.equal(fs.existsSync(path.join(root,'new.txt')),false);assert.equal(execFileSync('git',['diff','--cached'],{cwd:checkout}).toString(),staged);assert.equal(git(['status','--porcelain']).length,0)
  await p.reload({waitUntil:'networkidle'});await p.waitForFunction(()=>document.querySelectorAll('.result-text').length===1);await closeTerminals();await open();await p.getByLabel('会话开发操作').selectOption('handoff');await confirm();await p.waitForFunction(()=>document.querySelector('dialog.workspace-utilities')&&!document.querySelector('dialog.workspace-utilities').open)
  assert.equal((await api(`threads/${source}`)).run_options.isolation,'shared');assert.equal(fs.existsSync(checkout),true)
  assert.equal(fs.readFileSync(path.join(root,'sample.txt'),'utf8'),'uncommitted source');assert.equal(fs.readFileSync(path.join(root,'new.txt'),'utf8'),'new evidence');assert.equal(git(['diff','--cached']).toString(),staged);assert.equal(execFileSync('git',['status','--porcelain'],{cwd:checkout}).length,0)
  await p.setViewportSize({width:430,height:900});await open();assert.equal(await p.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth),true);assert.deepEqual(errors,[])
  console.log('PASS: official chat fork/rewind, legacy shared isolation, confirmation, original evidence/reload, staged+unstaged+untracked worktree handoff/return, retained files and narrow layout')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(error=>{console.error(error);process.exitCode=1})
