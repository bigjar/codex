// Actual Rust runtime, local fake model, real command-created PPT and browser clicks.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),{execFileSync}=require('node:child_process')
const {waitProject}=require('./ui-navigation.cjs')
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Use isolated tests/run.cjs file-delivery')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'nexus-delivery-')),seed=path.join(root,'seed.pptx')
 const output=fs.mkdtempSync(path.join(os.tmpdir(),'nexus-delivery-output-'))
 const xml={
 '[Content_Types].xml':'<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',
 'ppt/presentation.xml':'<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="r1"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>',
 'ppt/_rels/presentation.xml.rels':'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Target="slides/slide1.xml"/></Relationships>',
 'ppt/slides/slide1.xml':'<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Delivery"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>CHAT_DELIVERY_PPT</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>'}
 execFileSync('python3',['-c','import sys,json,zipfile\nwith zipfile.ZipFile(sys.argv[1],"w") as z:\n for p,s in json.loads(sys.argv[2]).items(): z.writestr(p,s)',seed,JSON.stringify(xml)])
 fs.writeFileSync(path.join(root,'note.txt'),'old text\n');fs.writeFileSync(path.join(root,'removed.txt'),'gone\n')
 fs.writeFileSync(path.join(root,'seed.png'),Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNQ6vj/HwAFIgKpyfy9eQAAAABJRU5ErkJggg==','base64'))
 const browser=await chromium.launch({headless:true,...process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{}})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',e=>errors.push(String(e)));page.setDefaultTimeout(20000)
  await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(page,root);await page.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();await waitProject(page,path.basename(root))
  await page.getByLabel('描述你想完成的任务').fill('FILE_DELIVERY_AUDIT '+JSON.stringify({root}));await page.getByRole('button',{name:'发送任务',exact:true}).click()
  const cards=page.getByRole('region',{name:'本轮交付文件'});await cards.waitFor({timeout:60000});await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
  assert.match(await cards.innerText(),/AI 行业趋势.pptx/);assert.match(await cards.innerText(),/note.txt/);assert.doesNotMatch(await cards.innerText(),/removed.txt|verify.tmp|seed.pptx/)
  const changes=page.getByLabel('本轮文件变更');await changes.locator('.delivery-change-file > summary').filter({hasText:'note.txt'}).waitFor();assert.equal(await changes.getByLabel('note.txt 本轮差异').isVisible(),false,'raw patches stay behind a per-file disclosure');await changes.locator('.delivery-change-file > summary').filter({hasText:'note.txt'}).press('Enter');await changes.getByLabel('note.txt 本轮差异').waitFor();assert.match(await changes.innerText(),/-old text/);assert.match(await changes.innerText(),/DELIVERY_SECOND_LINE/)
  // Inline code is enhanced only because the verified delivery contains this file.
  await page.locator('.markdown-message button.inline-file-reference').filter({hasText:'AI 行业趋势.pptx'}).click()
  const viewer=page.getByRole('region',{name:'富产物查看器'});await viewer.waitFor();await viewer.getByText('CHAT_DELIVERY_PPT',{exact:true}).first().waitFor()
  const download=page.waitForEvent('download');await cards.getByRole('button',{name:'下载 AI 行业趋势.pptx',exact:true}).click();const d=await download;assert.equal(d.suggestedFilename(),'AI 行业趋势.pptx');assert.deepEqual(fs.readFileSync(await d.path()),fs.readFileSync(seed))
  await page.reload({waitUntil:'networkidle'});await cards.waitFor();await cards.locator('.delivery-file-open').filter({hasText:'AI 行业趋势.pptx'}).click();await viewer.getByText('CHAT_DELIVERY_PPT',{exact:true}).first().waitFor()
  await cards.locator('.delivery-file-open').filter({hasText:'图片预览.png'}).click();const image=page.getByRole('dialog',{name:'图片预览.png',exact:true});await image.waitFor();await page.waitForFunction(()=>document.querySelector('.delivery-image-preview img')?.naturalWidth===1);await image.getByRole('button',{name:'关闭',exact:true}).click()
  await page.getByRole('button',{name:'源码第二行',exact:true}).click();await page.locator('.cm-content').filter({hasText:'DELIVERY_SECOND_LINE'}).waitFor()
  await page.waitForFunction(()=>[...document.querySelectorAll('.cm-lineNumbers .cm-activeLineGutter')].some(node=>node.textContent==='2'))
  assert.equal(await page.getByRole('link',{name:'外部文档',exact:true}).getAttribute('target'),'_blank');assert.equal(await page.getByRole('link',{name:'危险链接',exact:true}).count(),0)
  assert.equal(await page.locator('.markdown-message button button').count(),0);await page.locator('.markdown-message').getByRole('button',{name:'note.txt',exact:true}).click()
  await page.getByRole('button',{name:'绝对路径',exact:true}).click();await page.locator('.cm-content').filter({hasText:'DELIVERY_SECOND_LINE'}).waitFor()
  await page.getByRole('button',{name:'文件URI',exact:true}).click();await page.locator('.cm-content').filter({hasText:'DELIVERY_SECOND_LINE'}).waitFor();assert.equal(await page.locator('img[src^="file:"]').count(),0)
  // Old messages have no saved delivery: filename actions still use host validation.
  const threadId=await page.evaluate(()=>localStorage.getItem('agent-thread')),legacyRoute='**/api/threads/'+threadId
  await page.route(legacyRoute,async route=>{const response=await route.fetch(),body=await response.json();for(const message of body.messages||[]){delete message.delivery;for(const event of message.run_trace?.events||[])delete event.delivery}await route.fulfill({response,json:body})})
  await page.reload({waitUntil:'networkidle'});assert.equal(await cards.count(),0)
  await page.locator('.markdown-message button.inline-file-reference').filter({hasText:'AI 行业趋势.pptx'}).click();await viewer.getByText('CHAT_DELIVERY_PPT',{exact:true}).first().waitFor()
  await page.unroute(legacyRoute);await page.reload({waitUntil:'networkidle'});await cards.waitFor()
  if(process.env.FILE_DELIVERY_SCREENSHOT_PATH){await cards.locator('.delivery-file-open').filter({hasText:'AI 行业趋势.pptx'}).click();await viewer.getByText('CHAT_DELIVERY_PPT',{exact:true}).first().waitFor();await page.screenshot({path:process.env.FILE_DELIVERY_SCREENSHOT_PATH})}
  // A file removed after delivery stays in history but cannot be opened/downloaded.
  fs.unlinkSync(path.join(root,'AI 行业趋势.pptx'));await cards.locator('.delivery-file-open').filter({hasText:'AI 行业趋势.pptx'}).click();await page.getByText(/无法打开交付文件/).waitFor()
  // An older reply only named a PPT saved in a sibling output directory.
  // Adding that directory to the project must make both inline forms work
  // without making the old delivery record point at a different file.
  const siblingName='三城 复盘.pptx'
  fs.copyFileSync(seed,path.join(output,siblingName))
  await page.route(legacyRoute,async route=>{
   const response=await route.fetch(),body=await response.json()
   const last=body.messages.findLast(message=>message.role==='assistant')
   last.content+='\n\n`'+siblingName+'`\n\n[旧报告链接]('+encodeURIComponent(siblingName)+')'
   await route.fulfill({response,json:body})
  })
  await page.reload({waitUntil:'domcontentloaded'})
  const legacyPpt=page.getByRole('button',{name:siblingName,exact:true})
  await legacyPpt.click()
  await page.getByText(/项目目录中找不到此文件/).waitFor()
  const updated=await page.evaluate(async({threadId,root,output})=>{
   const detail=await fetch('/api/threads/'+threadId).then(r=>r.json())
   return (await fetch('/api/runtime/projects/'+detail.run_options.workspace_id,{
    method:'PATCH',headers:{'content-type':'application/json'},body:JSON.stringify({folders:[{path:root},{path:output}],primary_path:root,reviewed:true})
   })).ok
  },{threadId,root,output})
  assert.equal(updated,true)
  await legacyPpt.click()
  await viewer.getByText('CHAT_DELIVERY_PPT',{exact:true}).first().waitFor()
  const link=page.getByRole('button',{name:'旧报告链接',exact:true})
  const target=page.waitForResponse(response=>response.ok()&&response.url().includes('/dev/file-target')&&new URL(response.url()).searchParams.get('path')===siblingName)
  await link.click()
  assert.match((await (await target).json()).path,/^@root\/[^/]+\/三城 复盘\.pptx$/)
  await viewer.getByText('CHAT_DELIVERY_PPT',{exact:true}).first().waitFor()
  await page.setViewportSize({width:430,height:820});await page.waitForFunction(()=>document.documentElement.scrollWidth<=innerWidth);assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true)
  assert.deepEqual(errors,[]);console.log('PASS: shell-generated PPT, delivery cards, saved diff, preview/download, reload, legacy filename action, local line links, external/safe URL handling and deleted-file rejection')
 }finally{await browser.close();fs.rmSync(root,{recursive:true,force:true});fs.rmSync(output,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
