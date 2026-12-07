// Real isolated Rust host and production UI. Model calls use the local fixture.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path')
const {useNativeTools}=require('./ui-navigation.cjs')
;(async()=>{
 const base=process.env.TEST_BASE_URL;if(!base)throw Error('Use tests/run.cjs project-permissions')
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'project-permission-ui-')),root=path.join(temp,'second');fs.mkdirSync(root)
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})}),context=await browser.newContext({viewport:{width:1440,height:1000}}),page=await context.newPage(),errors=[]
 page.setDefaultTimeout(20000);page.on('pageerror',e=>errors.push(String(e)))
 const api=async(route,body,method=body===undefined?'GET':'POST')=>{const r=await fetch(base+'/api/'+route,{method,headers:{'Content-Type':'application/json'},body:body===undefined?undefined:JSON.stringify(body)});assert.ok(r.ok,await r.clone().text());return r.json()}
 const full={permission_mode:'full-access',full_access_approved:true},auto={permission_mode:'workspace-write',full_access_approved:false},readonly={permission_mode:'read-only',full_access_approved:false}
 const mode=label=>page.getByRole('button',{name:'权限：'+label,exact:true})
 const chooseFull=async()=>{
  const select=async()=>{await page.locator('.permission-trigger').click();await page.getByRole('menuitemradio').filter({hasText:'完全访问'}).click();await page.getByRole('dialog',{name:'批准完全访问'}).waitFor()}
  await select();await page.getByRole('button',{name:'取消',exact:true}).click();await mode('请求批准').waitFor();await select()
  const saved=page.waitForResponse(r=>r.url().endsWith('/permissions')&&r.request().method()==='PATCH');await page.getByRole('button',{name:'批准并启用',exact:true}).click();return saved
 }
 const setRestricted=async label=>{await page.locator('.permission-trigger').click();const saved=page.waitForResponse(r=>r.url().endsWith('/permissions')&&r.request().method()==='PATCH');void saved.catch(()=>{});await page.getByRole('menuitemradio').filter({hasText:label}).click();return saved}
 const preset=async id=>(await api('runtime/projects')).projects.find(p=>p.id===id).permission_preset
 const selectProject=async name=>{const button=page.getByRole('button',{name:`在 ${name} 新建任务`,exact:true});if(!await button.count())await page.locator('.thread-list>section[aria-label="项目"]').getByRole('button',{name:'展开显示',exact:true}).click();await button.click()}
 try{
  await page.goto(base,{waitUntil:'networkidle'});await mode('请求批准').waitFor()
  const source=(await api('runtime/projects')).projects.find(p=>p.id==='default');assert.match(source.path,/codex-workbench-browser-/)
  const peer=await page.context().newPage();await peer.goto(base,{waitUntil:'networkidle'});await peer.getByRole('button',{name:'权限：请求批准',exact:true}).waitFor()
  const failedUpgrade='**/api/runtime/projects/default/permissions';await page.route(failedUpgrade,route=>route.fulfill({status:500,contentType:'application/json',body:JSON.stringify({detail:'fixture upgrade failure'})}))
  assert.equal((await chooseFull()).status(),500);await page.getByText(/项目权限保存失败/).waitFor();await mode('请求批准').waitFor();assert.deepEqual(await preset('default'),auto);await page.unroute(failedUpgrade)
  let releaseList,notifyList,finishList;const listHeld=new Promise(resolve=>{releaseList=resolve}),listReached=new Promise(resolve=>{notifyList=resolve}),listFinished=new Promise(resolve=>{finishList=resolve})
  const listPattern='**/api/runtime/projects';await page.route(listPattern,async route=>{if(route.request().method()!=='GET')return route.continue();const response=await route.fetch();notifyList();await listHeld;await route.fulfill({response});finishList()})
  await page.getByRole('button',{name:`项目菜单 ${source.name}`,exact:true}).click();await page.getByRole('menuitem',{name:source.pinned?'取消置顶':'置顶',exact:true}).click();await listReached
  assert.ok((await chooseFull()).ok());releaseList();await listFinished;await page.unroute(listPattern);await mode('完全访问').waitFor();assert.deepEqual(await preset('default'),full)
  await peer.getByRole('button',{name:'新聊天',exact:true}).click();await peer.getByRole('button',{name:'权限：完全访问',exact:true}).waitFor();await peer.close()
  await page.getByRole('button',{name:'新聊天',exact:true}).click();await mode('完全访问').waitFor();await useNativeTools(page)
  await page.getByLabel('描述你想完成的任务').fill('PERMISSIONS_AUDIT '+JSON.stringify({kind:'full',extra:root}))
  const submitted=page.waitForRequest(r=>r.url().endsWith('/api/runs/stream')&&r.method()==='POST');await page.getByRole('button',{name:'发送任务',exact:true}).click();const request=(await submitted).postDataJSON();assert.equal(request.permission_mode,'full-access');assert.equal(request.full_access_approved,true)
  await page.waitForFunction(async id=>{const {runs}=await(await fetch('/api/runs?thread_id='+id)).json();return runs.some(r=>r.status==='completed')},request.thread_id);await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'});assert.equal(fs.readFileSync(path.join(root,'effect'),'utf8'),'completed')
  await page.reload({waitUntil:'networkidle'});await mode('完全访问').waitFor()
  // A fresh browser context has no local/sessionStorage authority to inherit.
  const cold=await browser.newContext(),coldPage=await cold.newPage();await coldPage.goto(base,{waitUntil:'networkidle'});await coldPage.getByRole('button',{name:'权限：完全访问',exact:true}).waitFor();await cold.close()
  await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await mode('请求批准').waitFor()
  const second=(await api('runtime/projects')).projects.find(p=>p.path===fs.realpathSync(root));assert.deepEqual(second.permission_preset,auto)
  assert.ok((await setRestricted('只读')).ok());await mode('只读').waitFor();assert.deepEqual(await preset('default'),full);assert.deepEqual(await preset(second.id),readonly)
  await page.getByRole('button',{name:'新聊天',exact:true}).click();await mode('只读').waitFor();await page.reload({waitUntil:'networkidle'});await mode('只读').waitFor()
  await selectProject(source.name);await mode('完全访问').waitFor()
  // Failed saves keep the current permission and durable default intact.
  const pattern='**/api/runtime/projects/default/permissions';await page.route(pattern,route=>route.fulfill({status:500,contentType:'application/json',body:JSON.stringify({detail:'fixture save failure'})}))
  assert.equal((await setRestricted('只读')).status(),500);await page.getByText(/项目权限保存失败/).waitFor();await mode('完全访问').waitFor();assert.deepEqual(await preset('default'),full);await page.unroute(pattern)
  let releaseSave,notifyHeld,finishSave;const held=new Promise(resolve=>{releaseSave=resolve}),reached=new Promise(resolve=>{notifyHeld=resolve}),saveFinished=new Promise(resolve=>{finishSave=resolve})
  await page.route(pattern,async route=>{const response=await route.fetch();notifyHeld();await held;await route.fulfill({response});finishSave()})
  const delayed=setRestricted('请求批准');await reached
  await selectProject(second.name);await mode('只读').waitFor();releaseSave();assert.ok((await delayed).ok());await saveFinished;await page.unroute(pattern);await mode('只读').waitFor();assert.deepEqual(await preset(second.id),readonly)
  await selectProject(source.name);await mode('请求批准').waitFor();await page.reload({waitUntil:'networkidle'});await mode('请求批准').waitFor()
  await selectProject(second.name);await mode('只读').waitFor();assert.ok((await setRestricted('请求批准')).ok())
  await api('runtime/projects/'+second.id,undefined,'DELETE');await api('runtime/projects/default',{pinned:!!source.pinned},'PATCH');assert.deepEqual(errors,[])
  console.log('PASS: project permission confirmation, new-chat actual full-access execution, reload/fresh browser restoration, project isolation, readonly/downgrade persistence and failed upgrade/downgrade/late-save isolation')
 }finally{await browser.close();fs.rmSync(temp,{recursive:true,force:true})}
})().catch(error=>{console.error(error);process.exitCode=1})
