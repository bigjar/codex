const {openContent,waitProject}=require('./ui-navigation.cjs')
// Requires the isolated fixed-model fixture server, never point at a business service.
const {chromium}=require('playwright');const assert=require('node:assert/strict');const fs=require('node:fs');const os=require('node:os');const path=require('node:path');
;(async()=>{
  if(!process.env.TEST_BASE_URL)throw Error('Set TEST_BASE_URL to an isolated fixed-model server')
  const root=fs.mkdtempSync(path.join(os.tmpdir(),'project-menu-'));fs.writeFileSync(path.join(root,'keep.txt'),'preserved')
  const b=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
  try{
    const p=await b.newPage({viewport:{width:1280,height:960}});const errors=[];p.on('pageerror',e=>errors.push(String(e)))
    await p.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
    await p.getByRole('button',{name:'打开项目文件夹',exact:true}).click();await require('./ui-navigation.cjs').addProjectFolder(p,root);await p.getByRole('dialog').getByRole('button',{name:'创建项目',exact:true}).click()
    const name=path.basename(root);await waitProject(p,name);const row=()=>p.locator('.project-heading').filter({has:p.getByRole('button',{name:`项目菜单 ${name}`,exact:true})})
    await p.getByLabel('描述你想完成的任务').fill('菜单验收任务');await p.getByRole('button',{name:'发送任务',exact:true}).click();await p.locator('.result-text').getByText('固定模型：任务已处理。',{exact:true}).waitFor()
    await row().locator('button[aria-controls]').hover();const info=p.getByRole('dialog',{name:`${name} 项目简介`});await info.waitFor();assert.match(await info.innerText(),/1 个任务/)
    const openMenu=async(button='left')=>{await p.getByRole('button',{name:`项目菜单 ${name}`,exact:true}).click({button});await p.getByRole('menu').waitFor()}
    await openMenu('right');await p.getByRole('menuitem',{name:'置顶',exact:true}).click();await p.getByRole('menu').waitFor({state:'hidden'});await p.reload({waitUntil:'networkidle'});await openMenu();await p.getByRole('menuitem',{name:'取消置顶',exact:true}).waitFor();await p.getByRole('menuitem',{name:'编辑',exact:true}).click()
    await p.getByLabel('项目简介',{exact:true}).fill('这是用于测试的项目简介');await p.getByRole('button',{name:'保存',exact:true}).click();await p.getByRole('dialog',{name:'编辑项目',exact:true}).waitFor({state:'hidden'})
    await row().locator('button[aria-controls]').hover();await info.waitFor();assert.match(await info.innerText(),/这是用于测试的项目简介/)
    await openMenu();await p.getByRole('menuitem',{name:'分区',exact:true}).click();await p.getByLabel('新建分区',{exact:true}).fill('测试分区');await p.getByRole('button',{name:'创建并移入',exact:true}).click();await p.getByRole('heading',{name:'测试分区',exact:true}).waitFor()
    await openMenu();await p.keyboard.press('Escape');await p.getByRole('menu').waitFor({state:'hidden'})
    await openMenu();await p.getByRole('menuitem',{name:'归档聊天',exact:true}).click();await row().locator('..').getByRole('button',{name:'菜单验收任务',exact:true}).waitFor({state:'hidden'})
    await openMenu();await p.getByRole('menuitem',{name:'恢复已归档聊天',exact:true}).click();await row().locator('..').getByRole('button',{name:'菜单验收任务',exact:true}).waitFor()
    await openMenu();if(process.env.SCREENSHOT_DIR){await p.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'project-menu.png')})}
    await p.getByRole('menuitem',{name:'移除项目',exact:true}).click();await p.getByRole('button',{name:`项目菜单 ${name}`,exact:true}).waitFor({state:'hidden'});assert.equal(fs.readFileSync(path.join(root,'keep.txt'),'utf8'),'preserved')
    assert.deepEqual(errors,[]);console.log('PASS: hover info, left/right menu, pin persistence, edit, section, Escape, archive/restore and remove preserving files')
  }finally{await b.close();fs.rmSync(root,{recursive:true,force:true})}
})().catch(e=>{console.error(e);process.exitCode=1})
