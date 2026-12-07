// Production UI + real isolated host/kernel; model and Desktop launch bridge are fixtures.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{execFileSync}=require('node:child_process')
const {waitProject}=require('./ui-navigation.cjs')
;(async()=>{
 const base=process.env.TEST_BASE_URL;if(!base)throw Error('Use tests/run.cjs thread-menu')
 const temp=fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'thread-menu-'))),root=path.join(temp,'source'),collection=path.join(temp,'collection');fs.mkdirSync(root);fs.mkdirSync(collection);fs.writeFileSync(path.join(root,'keep.txt'),'workspace must survive deletion')
 const git=args=>execFileSync('git',['-c','core.hooksPath=/dev/null',...args],{cwd:root,stdio:'pipe'});git(['init']);git(['add','.']);git(['-c','user.name=Fixture','-c','user.email=fixture@example.test','commit','-m','fixture'])
 const api=async(route,body,method=body===undefined?'GET':'POST')=>{const response=await fetch(base+'/api/'+route,{method,headers:body===undefined?undefined:{'content-type':'application/json'},body:body===undefined?undefined:JSON.stringify(body)}),value=await response.json();assert.equal(response.ok,true,JSON.stringify(value));return value}
 const originalSidebar=await api('runtime/sidebar'),browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const context=await browser.newContext({viewport:{width:1440,height:1000},permissions:['clipboard-read','clipboard-write']}),page=await context.newPage(),errors=[];page.on('pageerror',error=>errors.push(String(error)));page.setDefaultTimeout(20000)
  const shot=async name=>{if(process.env.THREAD_MENU_SCREENSHOTS){fs.mkdirSync(process.env.THREAD_MENU_SCREENSHOTS,{recursive:true});await page.screenshot({path:path.join(process.env.THREAD_MENU_SCREENSHOTS,name+'.png'),animations:'disabled'})}}
  await page.goto(base,{waitUntil:'networkidle'});await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(page,path.basename(root))
  const source=(await api('runtime/projects')).projects.find(p=>p.path===root);assert.ok(source)
  for(const title of ['菜单目标 A','菜单目标 B']){await page.getByLabel('描述你想完成的任务').fill(title);await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.locator('.result-text').getByText('固定模型：任务已处理。',{exact:true}).waitFor();await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'});if(title.endsWith('A'))await page.getByRole('button',{name:'新聊天',exact:true}).click()}
  const list=(await api('threads')).threads,a=list.find(t=>t.title==='菜单目标 A'),b=list.find(t=>t.title==='菜单目标 B');assert.ok(a&&b)
  const row=id=>page.locator('.thread-item[data-thread-id="'+id+'"] .thread-row').first()
  const ordering=async()=> (await api('threads')).threads.map(t=>({id:t.id,updated_at:t.updated_at}))
  const beforeOpen=await ordering()
  const sourceRows=()=>page.locator('#project-threads-'+source.id+' .thread-item').evaluateAll(nodes=>nodes.map(n=>n.dataset.threadId))
  const beforeRows=await sourceRows()
  await row(a.id).click()
  await page.locator('.workspace-thread-title').filter({hasText:'菜单目标 A'}).waitFor()
  await row(b.id).click()
  await page.locator('.workspace-thread-title').filter({hasText:'菜单目标 B'}).waitFor()
  assert.deepEqual(await ordering(),beforeOpen,'opening and reading chats must not touch update timestamps or list order')
  assert.deepEqual(await sourceRows(),beforeRows,'selection must not promote an older chat')
  const menu=()=>page.getByRole('menu',{name:'聊天操作',exact:true})
  const open=async id=>{await row(id).click({button:'right'});await menu().waitFor()}
  // Cold native inspection can exceed the menu's deadline. Opening must use
  // the revision already returned with detail, with no forced read-state RPC.
  let forcedMenuReads=0
  const coldRead=async route=>{if(route.request().method()==='GET'){forcedMenuReads++;await route.abort('timedout')}else await route.continue()}
  await page.route('**/api/threads/'+a.id+'/read-state',coldRead)
  await row(a.id).click({button:'right'});await menu().waitFor({timeout:4000})
  assert.equal(forcedMenuReads,0,'menu opening must not wait for a cold native read-state connection')
  await page.unroute('**/api/threads/'+a.id+'/read-state',coldRead)
  const labels=await menu().locator(':scope > button').evaluateAll(nodes=>nodes.map(n=>n.querySelector('.thread-context-label')?.textContent));assert.deepEqual(labels,['重命名','置顶','标记为未读','项目','分区','分叉','复制','在新窗口中打开','打开方式','归档','永久删除']);assert.equal(await page.getByRole('menuitem',{name:'分享',exact:true}).count(),0)
  await shot('web-context-menu');await page.getByRole('menuitem',{name:'重命名',exact:true}).click();await page.getByLabel('聊天名称',{exact:true}).fill('重命名后的 A');await page.getByLabel('聊天名称',{exact:true}).press('Enter');await row(a.id).getByText('重命名后的 A',{exact:true}).waitFor();assert.equal((await api('threads/'+a.id)).thread.title,'重命名后的 A');assert.equal(await page.locator('.workspace-thread-title').innerText(),'菜单目标 B','background target must not rename active chat')
  await row(a.id).focus();await page.keyboard.press('Shift+F10');await menu().waitFor();await page.getByRole('menuitem',{name:'置顶',exact:true}).click();await page.locator('section[aria-label="置顶"] [data-thread-id="'+a.id+'"]').waitFor()
  await open(a.id);await page.getByRole('menuitem',{name:'分区',exact:true}).hover();await page.getByRole('menuitem',{name:'新建分区…',exact:true}).click();await page.getByLabel('分区名称',{exact:true}).fill('项目');await page.getByRole('dialog').getByRole('button',{name:'创建',exact:true}).click();await page.getByRole('dialog').getByRole('alert').filter({hasText:'保留名称'}).waitFor();assert.equal((await api('threads/'+a.id)).thread.pinned,true)
  await page.getByLabel('分区名称',{exact:true}).fill('菜单测试分区');await page.getByRole('dialog').getByRole('button',{name:'创建',exact:true}).click();await page.locator('section[aria-label="菜单测试分区"] [data-thread-id="'+a.id+'"]').waitFor();assert.equal((await api('threads/'+a.id)).thread.pinned,false)
  const added=await api('runtime/projects',{path:collection}),other=added.project||added;await page.reload({waitUntil:'networkidle'});await row(a.id).waitFor()
  await open(a.id);await page.getByRole('menuitem',{name:'分区',exact:true}).hover();await page.getByRole('menuitemcheckbox',{name:'菜单测试分区',exact:true}).click()
  await open(a.id);await page.getByRole('menuitem',{name:'项目',exact:true}).hover();await page.getByRole('menuitem',{name:path.basename(collection),exact:true}).click();await page.getByRole('dialog',{name:'移动到项目',exact:true}).getByRole('button',{name:'移动',exact:true}).click();await page.locator('#project-threads-'+other.id+' [data-thread-id="'+a.id+'"]').waitFor();assert.equal((await api('threads/'+a.id)).thread.workspace_id,other.id,'project move updates execution root')
  await open(a.id);await page.getByRole('menuitem',{name:'复制',exact:true}).hover();await page.getByRole('menuitem',{name:'复制工作目录',exact:true}).click();assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),collection)
  await open(a.id);await page.getByRole('menuitem',{name:'复制',exact:true}).hover();await page.getByRole('menuitem',{name:'复制深度链接',exact:true}).click();assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),'nexus://threads/'+a.id)
  await open(a.id);await page.getByRole('menuitem',{name:'复制',exact:true}).hover();await page.getByRole('menuitem',{name:'复制为 Markdown',exact:true}).click();await page.getByRole('status').filter({hasText:'已将对话复制为 Markdown'}).waitFor();assert.match(await page.evaluate(()=>navigator.clipboard.readText()),/菜单目标 A[\s\S]*固定模型：任务已处理/)
  // The action intent and revision belong to the opened menu. A stale click cannot toggle a newer state backwards.
  const beforeReadMarks=await ordering()
  await open(a.id);const state=await api('threads/'+a.id+'/read-state');await api('threads/'+a.id+'/read-state',{operation:'unread',expected_revision:state.read_state.revision,operation_id:crypto.randomUUID()});await page.getByRole('menuitem',{name:'标记为未读',exact:true}).click();await page.getByRole('alert').filter({hasText:/冲突|版本/}).first().waitFor();assert.ok((await api('threads/'+a.id+'/read-state')).read_state.firstUnread)
  await open(a.id);await page.getByRole('menuitem',{name:'标记为已读',exact:true}).click();assert.equal((await api('threads/'+a.id+'/read-state')).read_state.firstUnread,null);await open(a.id);await page.getByRole('menuitem',{name:'标记为未读',exact:true}).click();await row(a.id).locator('.thread-unread-dot').waitFor();await page.reload({waitUntil:'networkidle'});await row(a.id).locator('.thread-unread-dot').waitFor();await row(a.id).click();await page.waitForFunction(id=>!document.querySelector('[data-thread-id="'+id+'"] .thread-unread-dot'),a.id)
  assert.deepEqual(await ordering(),beforeReadMarks,'marking unread/read and opening a chat preserves its update timestamp')
  await row(b.id).click();await open(a.id);await page.getByRole('menuitem',{name:'分叉',exact:true}).hover();await page.getByRole('menuitem',{name:'创建聊天分支',exact:true}).click();await page.getByRole('dialog').getByRole('button',{name:'创建分支',exact:true}).click();await page.getByRole('dialog').waitFor({state:'hidden'});assert.ok((await api('threads')).threads.length>list.length)
  const fork=(await api('threads')).threads.find(t=>t.id!==a.id&&t.id!==b.id&&t.title.includes('重命名后的 A'));assert.ok(fork)
  await open(a.id);const popupPromise=page.waitForEvent('popup');await page.getByRole('menuitem',{name:'在新窗口中打开',exact:true}).click();const popup=await popupPromise;await popup.waitForURL(url=>url.searchParams.get('thread')===a.id);await popup.close()
  // Same production business path with a controlled Desktop launch bridge; no actual app is opened.
  await page.evaluate(()=>{window.__launches=[];window.__nativeMenus=[];window.workbenchDesktop={getInfo:async()=>({platform:'darwin',windowMode:'main'}),editors:async()=>({launch_epoch:'fixture',preferences:{handlers:[]},identities:{}}),openThreadWorkspace:async value=>{window.__launches.push(value);return{status:'started'}},showThreadMenu:async value=>{window.__nativeMenus.push(value);return'workspace:finder'},cancelThreadMenu:async()=>{}}})
  await row(a.id).click({button:'right'});await page.waitForFunction(()=>window.__launches.length===1);const launched=await page.evaluate(()=>window.__launches[0]);assert.equal(launched.project_id,other.id);assert.equal(launched.thread_id,a.id);assert.equal(launched.expected_root,collection);assert.match(launched.expected_project_fingerprint,/^[a-f0-9]{64}$/);assert.equal(launched.target,'finder');assert.equal((await page.evaluate(()=>window.__nativeMenus[0].items)).some(item=>item.id==='share'),false)
  await page.evaluate(()=>{delete window.workbenchDesktop})
  await open(a.id);await page.getByRole('menuitem',{name:'永久删除',exact:true}).click();await page.getByRole('dialog',{name:'要删除聊天吗？',exact:true}).waitFor();await page.getByRole('dialog').getByRole('button',{name:'取消',exact:true}).click();assert.equal((await api('threads/'+a.id)).thread.id,a.id)
  await open(a.id);await page.getByRole('menuitem',{name:'永久删除',exact:true}).click();await page.getByRole('dialog').getByRole('button',{name:'删除',exact:true}).click();await page.locator('[data-thread-id="'+a.id+'"]').waitFor({state:'detached'});assert.equal((await fetch(base+'/api/threads/'+a.id)).status,404);assert.ok((await api('threads/'+fork.id)).messages.some(message=>message.content.includes('菜单目标 A')));assert.equal(fs.readFileSync(path.join(root,'keep.txt'),'utf8'),'workspace must survive deletion')
  await page.setViewportSize({width:430,height:700});await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));if(await page.locator('.workspace-sidebar-toggle').getAttribute('aria-expanded')==='false')await page.locator('.workspace-sidebar-toggle').click();await row(b.id).waitFor({state:'visible'});await row(b.id).click({button:'right',position:{x:30,y:20}});await menu().waitFor();const rect=await menu().boundingBox();assert.ok(rect.x>=0&&rect.y>=0&&rect.x+rect.width<=430&&rect.y+rect.height<=700);await shot('web-context-menu-narrow');await page.keyboard.press('Escape');assert.deepEqual(errors,[])
  console.log('PASS: real chat context menu/order/no-share, target rename, keyboard, pin/section/reserved-name/unpin, reviewed project move with actual target cwd, clipboard, read CAS/cold restore/open, native kernel fork, new window, controlled Desktop launch target, delete confirmation/source404/fork evidence/workspace preservation and narrow edges')
 }finally{
  const current=await api('runtime/sidebar');const alive=new Set((await api('threads')).threads.map(t=>t.id));await api('runtime/sidebar',{...originalSidebar,revision:current.revision,thread_sections:Object.fromEntries(Object.entries(originalSidebar.thread_sections).filter(([id])=>alive.has(id))),thread_projects:Object.fromEntries(Object.entries(originalSidebar.thread_projects||{}).filter(([id])=>alive.has(id)))},'PUT');await browser.close();fs.rmSync(temp,{recursive:true,force:true})
 }
})().catch(error=>{console.error(error);process.exitCode=1})
