const {paneAction}=require('./ui-navigation.cjs')
const {toggleTerminal}=require('./ui-navigation.cjs')
const {openContent,waitProject}=require('./ui-navigation.cjs')
// Real host and PTYs in a disposable project. No model or user workspace access.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path')
const wait=ms=>new Promise(resolve=>setTimeout(resolve,ms))
async function until(check,message){for(let i=0;i<100;i++){if(await check())return;await wait(50)}throw Error(message)}
const alive=pid=>{try{process.kill(pid,0);return true}catch{return false}}
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use isolated tests/run.cjs')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'shell-lifecycle-'))
 fs.writeFileSync(path.join(root,'draft.txt'),'original fixture\n')
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 let page,scope
 const ids=[],pids=new Map(),errors=[],posts=[]
 try{
  page=await browser.newPage({viewport:{width:1440,height:1000}});page.setDefaultTimeout(15000)
  page.on('pageerror',error=>errors.push(String(error)))
  page.on('request',request=>{if(request.method()==='POST'&&/\/dev\/terminals\?/.test(request.url()))posts.push(request.url())})
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
  await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(page,path.basename(root))
  await page.getByLabel('描述你想完成的任务').fill('Shell lifecycle A');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByText('固定模型：任务已处理。',{exact:true}).waitFor();await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
  const readScope=()=>page.locator('[data-shell-scope]').getAttribute('data-shell-scope')
  scope=JSON.parse((await readScope()).slice('nexus:shell:v1:'.length));assert.ok(scope[1])
  const state=()=>page.evaluate(key=>JSON.parse(localStorage.getItem(key)),`nexus:shell:v1:${JSON.stringify(scope)}`)
  const tab=id=>page.locator(`[id="shell-tab-terminal:${id}"]`)
  const content=id=>page.locator(`.terminal-content[data-terminal-id="${id}"]`)
  const list=async(target=scope)=>{const response=await fetch(`${process.env.TEST_BASE_URL}/api/runtime/projects/${encodeURIComponent(target[0])}/dev/terminals?${new URLSearchParams(target[1]?{thread_id:target[1]}:{})}`);assert.equal(response.status,200);return (await response.json()).terminals}
  const expectSessions=async(expected)=>{assert.deepEqual((await list()).map(s=>s.id).sort(),[...expected].sort());for(const id of expected)if(pids.has(id))assert.ok(alive(pids.get(id)),`PTY ${id} must retain original live PID`)}
  const selected=async()=>{const active=page.locator('.shell-pane--bottom .terminal-content');await active.waitFor();return active.getAttribute('data-terminal-id')}
  const writeMarker=async(id,label)=>{
   await content(id).locator('.xterm-helper-textarea').focus()
   await page.keyboard.type(`printf '%s%s\\n' 'LIFECYCLE_' '${label}'; echo $$ > lifecycle-${label}.pid`);await page.keyboard.press('Enter')
   await page.waitForFunction(({id,label})=>document.querySelector(`.terminal-content[data-terminal-id="${id}"] .xterm-screen`)?.textContent.includes(`LIFECYCLE_${label}`),{id,label})
   const file=path.join(root,`lifecycle-${label}.pid`)
   await until(()=>fs.existsSync(file)&&Number(fs.readFileSync(file,'utf8'))>0,'terminal did not write its actual PID')
   const pid=Number(fs.readFileSync(file,'utf8'));assert.ok(alive(pid));pids.set(id,pid)
  }
  const expectFocus=async id=>{await page.waitForFunction(id=>document.activeElement?.closest('.terminal-content')?.getAttribute('data-terminal-id')===id,id)}
  const move=async(id,destination)=>{await tab(id).click({button:'right'});await page.getByRole('menuitem',{name:`移到${destination}面板`,exact:true}).click();await content(id).waitFor();await expectFocus(id);await expectSessions(ids)}

  // Opening creates one actual Shell; hiding and reopening only reuses it.
  assert.equal(await page.locator('.terminal-content').count(),0)
  await toggleTerminal(page);const a=await selected();ids.push(a)
  await expectFocus(a);await writeMarker(a,'A');assert.equal(posts.length,1)
  await page.getByRole('button',{name:'隐藏终端',exact:true}).click();await page.locator('.shell-pane--bottom').waitFor({state:'hidden'});await expectSessions(ids)
  assert.equal(await page.evaluate(()=>!!document.activeElement?.closest('.shell-pane--bottom')),false,'hidden pane cannot retain keyboard focus')
  await toggleTerminal(page);assert.equal(await selected(),a);await expectFocus(a);assert.equal(posts.length,1)
  const bottomResizer=page.getByRole('separator',{name:'调整终端高度',exact:true})
  await bottomResizer.focus();await page.keyboard.press('Home')
  const dragBottom=async delta=>{const r=await bottomResizer.boundingBox();await page.mouse.move(r.x+r.width/2,r.y+2);await page.mouse.down();await page.mouse.move(r.x+r.width/2,r.y+2+delta);await page.mouse.up()}
  await dragBottom(40);assert.equal(await page.locator('.shell-pane--bottom').isVisible(),true);assert.equal(Number(await bottomResizer.getAttribute('aria-valuenow')),160,'120px raw drag clamps at minimum without collapsing')
  await dragBottom(85);await page.locator('.shell-pane--bottom').waitFor({state:'hidden'});await expectSessions(ids)
  await toggleTerminal(page);assert.equal(await selected(),a);await bottomResizer.dblclick();assert.equal(Number(await bottomResizer.getAttribute('aria-valuenow')),280);assert.equal(posts.length,1)
  await page.getByRole('button',{name:'新建终端',exact:true}).click();await page.waitForFunction(a=>document.querySelector('.shell-pane--bottom .terminal-content')?.getAttribute('data-terminal-id')!==a,a)
  const b=await selected();ids.push(b);assert.notEqual(a,b);await writeMarker(b,'B');assert.equal(posts.length,2)
  await tab(a).click();await expectFocus(a);await page.waitForFunction(id=>document.querySelector(`.terminal-content[data-terminal-id="${id}"] .xterm-screen`)?.textContent.includes('LIFECYCLE_A'),a)
  await tab(b).click();await expectFocus(b);await expectSessions(ids)

  // Browser native drag-and-drop changes tab order, not PTY identity.
  await tab(b).locator('..').dragTo(tab(a).locator('..'))
  await until(async()=>JSON.stringify((await state()).bottom.ids)===JSON.stringify([`terminal:${b}`,`terminal:${a}`]),'drag reorder was not persisted')
  assert.equal((await state()).bottom.active,`terminal:${b}`);await expectSessions(ids)
  await move(b,'左侧');assert.equal((await state()).side,'left');assert.deepEqual((await state()).content.ids,[`terminal:${b}`]);assert.equal(await page.locator('.shell-pane--content').count(),1)
  await move(b,'右侧');assert.equal((await state()).side,'right');assert.deepEqual((await state()).content.ids,[`terminal:${b}`]);assert.equal(await page.locator('.shell-pane--content').count(),1)
  await move(b,'底部');assert.deepEqual((await state()).bottom.ids,[`terminal:${a}`,`terminal:${b}`])

  const beforeRefresh=posts.length
  await page.reload({waitUntil:'domcontentloaded'});await content(b).waitFor();await expectSessions(ids);assert.equal(posts.length,beforeRefresh,'refresh must not start replacement PTYs')
  assert.equal((await state()).bottom.active,`terminal:${b}`)

  // A failed read retains saved identities. Retrying only the safe list GET
  // reconnects existing PTYs; it must never repeat a terminal creation POST.
  let failedList=false
  const isScopedList=url=>url.pathname.endsWith('/dev/terminals')&&url.searchParams.get('thread_id')===scope[1]
  const failListOnce=async route=>{if(route.request().method()==='GET'&&!failedList){failedList=true;await route.fulfill({status:503,contentType:'application/json',body:JSON.stringify({detail:'fixture list unavailable'})})}else await route.continue()}
  await page.route(isScopedList,failListOnce)
  await page.reload({waitUntil:'domcontentloaded'});await page.getByRole('button',{name:'重试读取终端',exact:true}).waitFor()
  assert.equal(failedList,true);assert.deepEqual((await state()).bottom.ids,[`terminal:${a}`,`terminal:${b}`]);assert.equal(posts.length,beforeRefresh)
  await expectSessions(ids)
  await page.getByRole('button',{name:'重试读取终端',exact:true}).click();await content(b).waitFor();await expectSessions(ids)
  assert.equal(posts.length,beforeRefresh);await page.unroute(isScopedList,failListOnce)

  // Closing the shell's editor tab has a distinct guard from discarding an
  // inner file draft. Both cancel and accepted close preserve the actual draft.
  await openContent(page,'文件');await page.locator('.explorer-entry').filter({hasText:'draft.txt'}).click()
  const editor=page.getByRole('textbox',{name:'编辑文件 draft.txt'})
  await editor.click();await page.keyboard.press('ControlOrMeta+End');await page.keyboard.type('unsaved retained draft')
  await page.locator('.editor-area .draft-status').getByText('草稿已保存',{exact:true}).waitFor()
  let guardMessage=''
  page.once('dialog',async dialog=>{guardMessage=dialog.message();await dialog.dismiss()})
  await paneAction(page,'关闭文件面板');assert.match(guardMessage,/草稿会保留/);assert.equal(await editor.isVisible(),true);assert.match(await editor.innerText(),/unsaved retained draft/)
  assert.equal(fs.readFileSync(path.join(root,'draft.txt'),'utf8'),'original fixture\n')
  page.once('dialog',dialog=>dialog.accept());await paneAction(page,'关闭文件面板');await page.locator('.shell-pane--content').waitFor({state:'hidden'})
  assert.equal((await state()).routes.some(route=>route.kind==='editor'),false)
  await openContent(page,'文件');await editor.waitFor();assert.match(await editor.innerText(),/unsaved retained draft/)
  assert.equal(fs.readFileSync(path.join(root,'draft.txt'),'utf8'),'original fixture\n')
  page.once('dialog',dialog=>dialog.accept());await paneAction(page,'关闭文件面板');await page.locator('.shell-pane--content').waitFor({state:'hidden'})

  // A new-chat scope has no inherited descriptors or PTY. A stale saved ID is
  // removed after real host reconciliation, without auto-creating a Shell.
  await page.getByRole('button',{name:'新聊天',exact:true}).click();await until(async()=>JSON.parse((await readScope()).slice('nexus:shell:v1:'.length))[1]===null,'new chat scope was not selected')
  assert.equal(await page.locator('.terminal-content').count(),0);assert.equal(await page.getByRole('tab',{name:/Shell/}).count(),0)
  const draftScope=[scope[0],null];assert.deepEqual(await list(draftScope),[])
  const fake='00000000-0000-4000-8000-000000000099',draftKey=`nexus:shell:v1:${JSON.stringify(draftScope)}`
  await page.evaluate(({key,fake})=>localStorage.setItem(key,JSON.stringify({version:1,routes:[{id:`terminal:${fake}`,kind:'terminal',sessionId:fake}],content:{ids:[],active:null,open:false},bottom:{ids:[`terminal:${fake}`],active:`terminal:${fake}`,open:true},side:'right',full:false,focus:'bottom'})),{key:draftKey,fake})
  await page.reload({waitUntil:'domcontentloaded'})
  await page.waitForFunction(key=>{const saved=JSON.parse(localStorage.getItem(key)||'null');return saved&&saved.routes.length===0&&!saved.bottom.open},draftKey)
  assert.equal(await page.locator('.terminal-content').count(),0);assert.deepEqual(await list(draftScope),[]);assert.equal(posts.length,beforeRefresh)
  await page.getByRole('button',{name:'Shell lifecycle A',exact:true}).click();await content(b).waitFor();await expectSessions(ids);assert.equal(posts.length,beforeRefresh)

  // Closing other tabs must await all real DELETEs rather than silently skip
  // later terminals behind the mutation lock; last close removes the pane.
  await page.getByRole('button',{name:'新建终端',exact:true}).click();await page.waitForFunction(b=>document.querySelector('.shell-pane--bottom .terminal-content')?.getAttribute('data-terminal-id')!==b,b)
  const c=await selected();ids.push(c);await writeMarker(c,'C');await expectSessions(ids);assert.equal(posts.length,3)

  // The real backend creates a fourth PTY, but its POST response is delayed.
  // Hiding during that flight must win over the late reveal continuation.
  let heldSession,releaseCreation
  const creationGate=new Promise(resolve=>{releaseCreation=resolve})
  const holdCreation=async route=>{if(route.request().method()==='POST'&&!heldSession){const response=await route.fetch();assert.equal(response.status(),200);heldSession=await response.json();await creationGate;await route.fulfill({response})}else await route.continue()}
  await page.route(isScopedList,holdCreation)
  let d
  try{
   await page.getByRole('button',{name:'新建终端',exact:true}).click();await until(()=>!!heldSession,'real create response was not captured')
   d=heldSession.id;ids.push(d)
   await page.getByRole('button',{name:'隐藏终端',exact:true}).click();await page.locator('.shell-pane--bottom').waitFor({state:'hidden'})
   const toggle=page.getByRole('button',{name:'更多聊天操作',exact:true});await toggle.focus()
   releaseCreation()
   await until(async()=>(await state()).routes.some(route=>route.sessionId===d),'late-created terminal descriptor was not retained')
   assert.equal((await state()).bottom.open,false);assert.equal((await state()).bottom.active,`terminal:${c}`)
   assert.equal(await page.locator('.shell-pane--bottom').isVisible(),false);assert.equal(await toggle.evaluate(node=>document.activeElement===node),true,'late creation must not steal focus')
   await expectSessions(ids);assert.equal(posts.length,4)
   const command="printf '%s%s\\n' 'LIFECYCLE_' 'D'; echo $$ > lifecycle-D.pid\n"
   const input=await fetch(`${process.env.TEST_BASE_URL}/api/runtime/projects/${encodeURIComponent(scope[0])}/dev/terminals/${encodeURIComponent(d)}/input?${new URLSearchParams({thread_id:scope[1]})}`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({thread_id:scope[1],root:heldSession.root,data:Buffer.from(command).toString('base64'),input_id:require('node:crypto').randomUUID()})})
   assert.equal(input.status,200)
   const pidFile=path.join(root,'lifecycle-D.pid');await until(()=>fs.existsSync(pidFile)&&Number(fs.readFileSync(pidFile,'utf8'))>0,'hidden new PTY did not execute its fixture input')
   pids.set(d,Number(fs.readFileSync(pidFile,'utf8')));assert.ok(alive(pids.get(d)),'late-created hidden PTY is real and alive')
   await toggleTerminal(page);await page.locator('.shell-pane--bottom').waitFor();await tab(d).click();await expectFocus(d)
   await page.waitForFunction(id=>document.querySelector(`.terminal-content[data-terminal-id="${id}"] .xterm-screen`)?.textContent.includes('LIFECYCLE_D'),d)
   await expectSessions(ids);assert.equal(posts.length,4,'manual reopen reuses the hidden late-created PTY')
  }finally{releaseCreation();await page.unroute(isScopedList,holdCreation)}
  await tab(a).click({button:'right'});await page.getByRole('menuitem',{name:'关闭其他标签',exact:true}).click()
  await until(async()=>(await list()).length===1,'close other tabs did not release all three other PTYs')
  await expectSessions([a]);await until(()=>[b,c,d].every(id=>!alive(pids.get(id))),'closed terminal PIDs remained alive')
  await tab(a).locator('..').getByRole('button',{name:/结束终端/}).click();await page.locator('.shell-pane--bottom').waitFor({state:'hidden'});assert.deepEqual(await list(),[]);await until(()=>!alive(pids.get(a)),'last terminal PID remained alive')
  assert.deepEqual((await state()).bottom,{ids:[],active:null,open:false});assert.equal(posts.length,4)
  assert.deepEqual(errors,[])
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'shell-lifecycle.png')})
  console.log('PASS: real PTY auto-open/reuse/new, PID-preserving tab activation/drag/docking, focus/hide including late-create race, refresh and failed-list retry, dirty editor close guard/draft retention, stale/new-chat isolation and sequential close-other/last cleanup')
 }finally{
  if(scope)for(const session of await fetch(`${process.env.TEST_BASE_URL}/api/runtime/projects/${encodeURIComponent(scope[0])}/dev/terminals?${new URLSearchParams({thread_id:scope[1]})}`).then(r=>r.json()).then(r=>r.terminals).catch(()=>[]))await fetch(`${process.env.TEST_BASE_URL}/api/runtime/projects/${encodeURIComponent(scope[0])}/dev/terminals/${encodeURIComponent(session.id)}?${new URLSearchParams({thread_id:scope[1]})}`,{method:'DELETE'}).catch(()=>{})
  await browser.close();fs.rmSync(root,{recursive:true,force:true})
 }
})().catch(error=>{console.error(error);process.exitCode=1})
