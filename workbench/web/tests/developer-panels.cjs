const {reviewFile,reviewSource,reviewFileAction,reviewBranch,reviewCommit,reviewOptions}=require('./ui-navigation.cjs')
const {fileAction}=require('./ui-navigation.cjs')
const {toggleTerminal}=require('./ui-navigation.cjs')
const {chatView}=require('./ui-navigation.cjs')
const {workspaceAction}=require('./ui-navigation.cjs')
const {openContent,waitProject}=require('./ui-navigation.cjs')
// Actual Rust API, disposable Git workspace, CodeMirror and real PTY/xterm.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{execFileSync}=require('node:child_process')
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Set isolated TEST_BASE_URL')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'developer-panels-'))
 const git=(...args)=>execFileSync('git',args,{cwd:root,env:{...process.env,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8'})
 git('init');git('config','user.name','Fixture');git('config','user.email','fixture@example.invalid')
 fs.writeFileSync(path.join(root,'code.ts'),'const count = 1\r\n');git('add','code.ts');git('commit','-m','fixture')
 fs.writeFileSync(path.join(root,'other.txt'),'other')
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(15000)
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
  await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(page,path.basename(root))
  await openContent(page,'文件');await page.locator('.explorer-entry').getByText('code.ts',{exact:false}).click()
  const editor=()=>page.getByRole('textbox',{name:'编辑文件 code.ts'})
  await editor().click();await page.keyboard.press('ControlOrMeta+f');await page.locator('.cm-search input[name=search]').fill('count');await page.keyboard.press('Escape');
  await editor().click();await page.keyboard.press('ControlOrMeta+End');await page.keyboard.type('// 草稿');await page.getByText('未保存',{exact:true}).waitFor()
  await chatView(page,false);assert.equal(await page.getByRole('button',{name:'发送任务',exact:true}).isDisabled(),true)
  await openContent(page,'文件');assert.match(await editor().innerText(),/草稿/)
  await page.locator('.explorer-entry').getByText('other.txt',{exact:false}).click();await page.locator('.shell-tabs').getByRole('tab',{name:'code.ts ●',exact:true}).click();assert.match(await editor().innerText(),/草稿/)
  await editor().click();await page.keyboard.press('ControlOrMeta+s');await page.getByRole('status').getByText('已保存',{exact:true}).waitFor();assert.equal(fs.readFileSync(path.join(root,'code.ts'),'utf8'),'const count = 1\r\n// 草稿')
  await editor().click();await page.keyboard.press('ControlOrMeta+End');await page.keyboard.type(' conflict');fs.writeFileSync(path.join(root,'code.ts'),'external\r\n')
  await page.getByRole('button',{name:'保存 ⌘S',exact:true}).click();await page.getByRole('alert').getByText(/文件已被其他操作修改/).waitFor();assert.match(await editor().innerText(),/conflict/);assert.equal(fs.readFileSync(path.join(root,'code.ts'),'utf8'),'external\r\n')
  // Draft survives page refresh; explicit discard is required before rereading.
  page.once('dialog',dialog=>dialog.accept());await page.reload();await openContent(page,'文件');await editor().waitFor();assert.match(await editor().innerText(),/conflict/)
  page.once('dialog',dialog=>dialog.accept());await page.getByRole('button',{name:'重新读取',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.cm-content')?.textContent==='external');
  await page.locator('.explorer-entry').filter({hasText:'other.txt'}).click();fs.writeFileSync(path.join(root,'other.txt'),'换行\r\n保留\r\n');await page.getByRole('button',{name:'重新读取',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.cm-content')?.textContent.includes('保留'));assert.equal(await page.getByText('未保存',{exact:true}).count(),0);await page.getByRole('button',{name:'保存 ⌘S',exact:true}).click();await page.getByRole('status').getByText('已保存',{exact:true}).waitFor();assert.equal(fs.readFileSync(path.join(root,'other.txt'),'utf8'),'换行\r\n保留\r\n');
  await fileAction(page,'新建文件');await page.getByLabel('新文件相对路径').fill('new.txt');await page.getByRole('button',{name:'创建草稿',exact:true}).click();await page.getByRole('textbox',{name:'编辑文件 new.txt'}).click();await page.keyboard.type('新文件');await page.getByRole('button',{name:'保存 ⌘S',exact:true}).click();await page.getByRole('status').getByText('已保存',{exact:true}).waitFor();assert.equal(fs.readFileSync(path.join(root,'new.txt'),'utf8'),'新文件')
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'file-editor.png')})
  await openContent(page,'Git / 评审');await page.locator('.review-tree-row').filter({hasText:'code.ts'}).click();await page.locator('.diff-line--add').getByText('external',{exact:true}).waitFor()
  await reviewFile(page,'code.ts').getByRole('button',{name:'评审新行 1',exact:true}).click();await page.getByLabel('行级评审意见').fill('请检查这一处改动');await page.getByRole('button',{name:'保存评审意见',exact:true}).click();await page.locator('.review-comments').getByText('请检查这一处改动',{exact:true}).waitFor()
  await page.waitForFunction(()=>{const comments=document.querySelector('.review-comments');return comments&&comments.getBoundingClientRect().bottom<=innerHeight})
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'git-review.png')})
  await reviewFileAction(page,'code.ts','暂存文件');await reviewSource(page,'已暂存');await page.locator('.review-tree-row[data-path="code.ts"]').click();await Promise.all([page.waitForResponse(response=>response.url().includes('/git/stage')&&response.request().method()==='POST'&&response.ok()),reviewFileAction(page,'code.ts','对文件取消暂存')]);assert.equal(git('diff','--cached'),'');assert.equal(fs.readFileSync(path.join(root,'code.ts'),'utf8'),'external\r\n')
  await reviewSource(page,'未暂存');await page.locator('.review-tree-row[data-path="code.ts"]').click();await reviewFileAction(page,'code.ts','交给 Codex 审查');await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('请审查当前工作目录'))
  // The shipped AppShell docks its bottom pane below the whole chat/composer area.
  assert.equal(await page.locator('.terminal-panel').count(),0)
  await toggleTerminal(page)
  const assertBottomDock=async()=>{
   await page.locator('.terminal-panel').waitFor()
   await page.waitForFunction(()=>document.querySelector('.composer-wrap').getBoundingClientRect().bottom<=document.querySelector('.terminal-panel').getBoundingClientRect().top+1,{},{timeout:2000}).catch(async error=>{await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR||os.tmpdir(),'terminal-layout-failure.png')});console.error(await page.evaluate(()=>Object.fromEntries(['.workspace-main','.workspace-panels','.workspace-body','.composer-wrap','.terminal-panel'].map(selector=>[selector,document.querySelector(selector).getBoundingClientRect().toJSON()]))));throw error})
   const layout=await page.evaluate(()=>{const rect=selector=>{const r=document.querySelector(selector).getBoundingClientRect();return{top:r.top,bottom:r.bottom,height:r.height}};return{terminal:rect('.terminal-panel'),main:rect('.workspace-main'),panels:rect('.workspace-panels'),composer:rect('.composer-wrap'),insideChat:!!document.querySelector('.workspace-body .terminal-panel'),viewport:innerHeight}})
   assert.equal(layout.insideChat,false)
   assert.ok(layout.panels.bottom<=layout.terminal.top+1)
   assert.ok(layout.composer.bottom<=layout.terminal.top+1,'terminal must stay below the composer')
   assert.ok(layout.terminal.bottom<=layout.viewport+1)
   assert.ok(layout.terminal.height<=Math.max(160,layout.main.height*.5)+1)
   return layout
  }
  assert.equal(Math.round((await assertBottomDock()).terminal.height),280)
  const separator=page.getByRole('separator',{name:'调整终端高度',exact:true})
  await page.waitForFunction(()=>Number(document.querySelector('.terminal-resize-handle').getAttribute('aria-valuemax'))>=320)
  const handle=await separator.boundingBox();await page.mouse.move(handle.x+handle.width/2,handle.y+2);await page.mouse.down();await page.mouse.move(handle.x+handle.width/2,handle.y-38);await page.mouse.up()
  assert.equal(Math.round((await assertBottomDock()).terminal.height),320)
  await separator.focus();await page.keyboard.press('Home');assert.equal(Math.round((await assertBottomDock()).terminal.height),160)
  for(let i=0;i<6;i++)await page.keyboard.press('ArrowUp')
  await workspaceAction(page,'浏览器');await page.locator('.browser-panel').waitFor()
  assert.ok(await page.evaluate(()=>document.querySelector('.browser-panel').getBoundingClientRect().bottom<=document.querySelector('.terminal-panel').getBoundingClientRect().top+1))
  await assertBottomDock();await workspaceAction(page,'浏览器')
  const previousTerminal=await page.locator('.terminal-content').getAttribute('data-terminal-id')
  await page.getByRole('button',{name:'新建终端',exact:true}).click();await page.waitForFunction(previous=>{const current=document.querySelector('.terminal-content')?.getAttribute('data-terminal-id');return current&&current!==previous},previousTerminal);await page.locator('.xterm-helper-textarea').waitFor();await page.locator('.xterm-helper-textarea').focus();await page.keyboard.type("printf 'UI终端成功\\n'; pwd");await page.keyboard.press('Enter');await page.waitForFunction(root=>document.querySelector('.xterm-screen')?.textContent.includes('UI终端成功')&&document.querySelector('.xterm-screen')?.textContent.includes(root),root)
  await page.locator('.xterm-helper-textarea').focus();await page.keyboard.type('for i in '+Array.from({length:150},(_,i)=>i+1).join(' ')+`; do printf 'RETAIN-%s\\n' "$i"; done`);await page.keyboard.press('Enter');await page.waitForFunction(()=>document.querySelector('.xterm-screen')?.textContent.includes('RETAIN-150'))
  // xterm 6 owns its SmoothScrollableElement; the legacy viewport element
  // no longer exposes the live position through native scrollTop.
  const bottomRows=await page.locator('.xterm-rows').textContent();await page.locator('.xterm-screen').hover();await page.mouse.wheel(0,-600)
  await page.waitForFunction(bottom=>document.querySelector('.xterm-rows')?.textContent!==bottom,bottomRows);const scrolledRows=await page.locator('.xterm-rows').textContent();assert.notEqual(scrolledRows,bottomRows)
  await page.getByRole('button',{name:'隐藏终端',exact:true}).click();await toggleTerminal(page);await page.locator('.xterm-rows').waitFor();await page.waitForFunction(expected=>document.querySelector('.xterm-rows')?.textContent===expected,scrolledRows);assert.equal(await page.locator('.xterm-rows').textContent(),scrolledRows,'hiding and remounting must retain actual terminal scrollback view')
  assert.equal(Math.round((await assertBottomDock()).terminal.height),280)
  await page.locator('.xterm-helper-textarea').focus();await page.keyboard.type('sleep 20');await page.keyboard.press('Enter');await page.waitForTimeout(200);await page.keyboard.press('Control+c');await page.keyboard.type("printf '中断后成功\\n'");await page.keyboard.press('Enter');await page.waitForFunction(()=>document.querySelector('.xterm-screen')?.textContent.includes('中断后成功'))
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'developer-panels.png')})
  await page.getByRole('button',{name:'结束终端 Shell 2',exact:true}).click();await page.getByRole('tab',{name:'Shell 1',exact:true}).waitFor()
  await page.setViewportSize({width:1000,height:650});await openContent(page,'Git / 评审');await page.locator('.review-tree-row').filter({hasText:'code.ts'}).click();await page.waitForFunction(()=>{const comments=document.querySelector('.review-comments');return comments&&comments.getBoundingClientRect().bottom<=innerHeight});
  await openContent(page,'文件');await page.waitForFunction(()=>{const panel=document.querySelector('.terminal-panel');return panel&&panel.getBoundingClientRect().bottom<=innerHeight});
  await chatView(page,false);await assertBottomDock()
  await page.getByRole('button',{name:'权限：请求批准',exact:true}).click()
  assert.ok(await page.getByRole('menu').getByRole('menuitemradio').first().evaluate(node=>{const r=node.getBoundingClientRect();return node.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}),'terminal layout must not clip composer menus')
  await page.getByRole('button',{name:'权限：请求批准',exact:true}).click()
  await page.setViewportSize({width:390,height:844});await assertBottomDock()
  if(process.env.SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'terminal-mobile.png')})
  await page.setViewportSize({width:1440,height:1000})
  // Viewport resize can finish before ResizeObserver restores the persisted
  // 280px dock from the narrow viewport's clamp. Read drag coordinates only
  // after the actual panel, ARIA values and hit target agree on that layout.
  await page.waitForFunction(()=>{const panel=document.querySelector('.terminal-panel'),handle=document.querySelector('.terminal-resize-handle'),shell=document.querySelector('.workspace-main');if(!panel||!handle||!shell)return false;const p=panel.getBoundingClientRect(),h=handle.getBoundingClientRect(),hit=document.elementFromPoint(h.x+h.width/2,h.y+h.height/2);return innerWidth===1440&&innerHeight===1000&&Math.round(p.height)===280&&Number(handle.getAttribute('aria-valuenow'))===280&&Number(handle.getAttribute('aria-valuemax'))===Math.round(Math.max(160,shell.clientHeight*.5))&&h.top<=p.top&&h.bottom>=p.top&&hit===handle})
  const collapse=await separator.boundingBox(),collapseHeight=(await page.locator('.terminal-panel').boundingBox()).height,collapseX=collapse.x+collapse.width/2,collapseY=collapse.y+collapse.height/2;await page.mouse.move(collapseX,collapseY);await page.mouse.down();await page.mouse.move(collapseX,collapseY+collapseHeight-40);await page.mouse.up();await page.waitForFunction(()=>!document.querySelector('.terminal-panel'))
  assert.deepEqual(errors,[]);console.log('PASS: editor drafts/CRLF/Cmd-S/conflicts/reload/create, real Git stage/unstage/inline review/Agent draft, bottom terminal layout/resize/collapse/mobile and PTY input/replay/Ctrl+C/close')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
