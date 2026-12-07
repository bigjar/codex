const {openContent,waitProject}=require('./ui-navigation.cjs')
// Run only against an isolated fixed-model fixture service.
const {chromium}=require('playwright');const assert=require('node:assert/strict');const fs=require('node:fs');const os=require('node:os');const path=require('node:path');
;(async()=>{
 if(!process.env.TEST_BASE_URL)throw Error('Set TEST_BASE_URL to an isolated fixed-model server')
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'thread-actions-'))
 const b=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 let previousPreferences
 const sidebar=async(value)=>{const response=await fetch(process.env.TEST_BASE_URL+'/api/runtime/sidebar',value?{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify(value)}:undefined);const result=await response.json();assert.equal(response.ok,true,JSON.stringify(result));return result}
 try{
  // This fixture exercises recent pin ordering. Manual ordering is tested by
  // ux-alignment and deliberately preserves pins from preceding fixture scopes.
  previousPreferences=await sidebar();await sidebar({...previousPreferences,sort:'updated_at'})
  const p=await b.newPage({viewport:{width:1280,height:900}});const errors=[];p.on('pageerror',e=>errors.push(String(e)))
  await p.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'});await p.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(p,root);await p.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click();const name=path.basename(root);await waitProject(p,name)
  for(const title of ['聊天操作 A','聊天操作 B']){
   await p.getByLabel('描述你想完成的任务').fill(title);await p.getByRole('button',{name:'发送任务',exact:true}).click();await p.locator('.result-text').getByText('固定模型：任务已处理。',{exact:true}).waitFor();await p.getByRole('button',{name:'新聊天',exact:true}).click()
  }
  const section=p.locator('.sidebar-project-group').filter({has:p.getByRole('button',{name:`项目菜单 ${name}`,exact:true})});const chat=title=>p.locator('.thread-list .thread-item').filter({has:p.getByRole('button',{name:title,exact:true})});const pinned=p.locator('.thread-list').getByRole('region',{name:'置顶',exact:true})
  await chat('聊天操作 A').locator('.thread-row').hover();const tooltip=p.getByRole('tooltip');await tooltip.waitFor();assert.match(await tooltip.innerText(),/聊天操作 A/);assert.match(await tooltip.innerText(),new RegExp(name));assert.equal(await tooltip.locator('time').count(),1)
  if(process.env.SCREENSHOT_DIR)await p.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'thread-info.png')})
  await chat('聊天操作 A').getByRole('button',{name:'置顶聊天 聊天操作 A',exact:true}).click();await chat('聊天操作 A').getByRole('button',{name:'取消置顶聊天 聊天操作 A',exact:true,includeHidden:true}).waitFor({state:'attached'});assert.equal(await pinned.locator('.thread-row').first().innerText(),'聊天操作 A');assert.equal(await section.getByRole('button',{name:'聊天操作 A',exact:true}).count(),0,'pinned chat must not duplicate in its project group')
  await p.reload({waitUntil:'networkidle'});assert.equal(await pinned.locator('.thread-row').first().innerText(),'聊天操作 A');await chat('聊天操作 A').hover();await chat('聊天操作 A').getByRole('button',{name:'归档聊天 聊天操作 A',exact:true}).click();await section.locator('.archived-thread-list > summary').waitFor();assert.equal(await chat('聊天操作 B').isVisible(),true);assert.equal(await chat('聊天操作 A').isVisible(),false)
  await section.locator('.archived-thread-list > summary').click();await chat('聊天操作 A').hover();await chat('聊天操作 A').getByRole('button',{name:'恢复聊天 聊天操作 A',exact:true}).click();await section.locator('.archived-thread-list').waitFor({state:'detached'});assert.equal(await pinned.locator('.thread-row').first().innerText(),'聊天操作 A')
  await chat('聊天操作 A').hover();await chat('聊天操作 A').getByRole('button',{name:'取消置顶聊天 聊天操作 A',exact:true}).click();await chat('聊天操作 A').getByRole('button',{name:'置顶聊天 聊天操作 A',exact:true,includeHidden:true}).waitFor({state:'attached'});assert.equal(await section.locator('.thread-row').first().innerText(),'聊天操作 B')
  await chat('聊天操作 A').locator('.thread-row').click();await p.locator('.result-text').getByText('固定模型：任务已处理。',{exact:true}).waitFor();assert.deepEqual(errors,[])
  console.log('PASS: hover details/actions, pin order persists, individual archive/restore, unpin and retained messages')
 }finally{if(previousPreferences){const current=await sidebar();await sidebar({...previousPreferences,revision:current.revision})}await b.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
