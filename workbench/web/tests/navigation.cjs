const draftFixture=require('./draft-fixture.cjs')()
// Full API fixtures: navigation and scheduling actions never touch business data.
const {chromium} = require('playwright')
const assert = require('node:assert/strict')
const fs = require('node:fs')

;(async () => {
  const screenshots = process.env.SCREENSHOT_DIR || '/tmp/codex-workbench-navigation-20261009'
  fs.mkdirSync(screenshots, {recursive:true})
  const browser = await chromium.launch({headless:true, ...(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {})})
  try {
    const page = await browser.newPage({viewport:{width:1440,height:1000}})
    const errors = []; page.on('pageerror', error => errors.push(String(error)))
    let failUpdate = false, mutations = 0
    let tasks = [{id:'daily',name:'每日项目检查',prompt:'检查项目状态并汇总待处理事项。',schedule_type:'cron',cron:'0 9 * * *',timezone:'Asia/Shanghai',next_run_at:'2026-10-10T01:00:00Z',enabled:true,last_status:'pending'},
      {id:'done',name:'已完成的一次任务',prompt:'生成一次检查报告。',schedule_type:'once',timezone:'Asia/Shanghai',next_run_at:null,enabled:false,last_status:'success'}]
    await page.addInitScript(() => localStorage.setItem('agent-thread','navigation-fixture'))
    await page.route('**/api/**', async route => {
 if(await draftFixture(route))return

      const request = route.request(), url = new URL(request.url()), pathname = url.pathname
      let data = {}, status = 200
      if (pathname === '/api/health') data = {model:{provider:'模拟服务',model:'fixture',configured:true}}
      else if (pathname === '/api/threads') data = {threads:[{id:'navigation-fixture',title:'检查项目的主要功能',workspace_id:'default'}]}
      else if (pathname === '/api/threads/navigation-fixture') data = {thread:{id:'navigation-fixture',title:'检查项目的主要功能'},messages:[{id:1,role:'assistant',content:'## 项目分析\n\n保留这段历史回答。'}],memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[]}}
      else if (pathname === '/api/runtime/projects') data = {projects:[{id:'default',name:'langgraph',path:'/tmp/fixture',available:true}]}
      else if (pathname === '/api/runtime/options') data = {workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}}
      else if (pathname === '/api/runtime/memories') data = {memories:[]}
      else if (pathname === '/api/runs') data = {runs:[]}
      else if (pathname === '/api/scheduled-tasks') data = {tasks}
      else if (pathname.startsWith('/api/scheduled-tasks/')) {
        mutations++
        const id = pathname.split('/').pop()
        if (request.method() === 'PATCH') {
          if (failUpdate) {status = 500; data = {detail:'模拟更新失败'}}
          else {const task = tasks.find(t => t.id === id); task.enabled = request.postDataJSON().enabled; data = {task}}
        } else if (request.method() === 'DELETE') tasks = tasks.filter(t => t.id !== id)
      } else if (pathname === '/api/integrations/plugins') data = {installed:[],catalog:[],errors:[]}
      else if (pathname === '/api/integrations/skills') data = {skills:[],errors:[]}
      else if (pathname === '/api/integrations/connectors') data = {connectors:[]}
      await route.fulfill({status,json:data})
    })
    await page.goto(process.env.TEST_BASE_URL || 'http://127.0.0.1:8774/',{waitUntil:'networkidle'})
    const rail = page.getByLabel('应用导航', {exact:true})
    const nav = name => rail.getByRole('button',{name,exact:true})
    const noOverflow = async () => assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth + 2),false)
    const draft = page.getByLabel('描述你想完成的任务')
    await page.getByText('保留这段历史回答。', {exact:true}).waitFor()
    const frame=await page.evaluate(()=>{const rect=s=>{const r=document.querySelector(s).getBoundingClientRect();return{x:r.x,y:r.y,width:r.width,height:r.height}};return{rail:rect('.navigation-rail'),sidebar:rect('.sidebar'),sidebarHeader:rect('.sidebar-header'),main:rect('.workspace'),header:rect('.workspace-header')}})
    assert.deepEqual(frame.rail,{x:0,y:44,width:52,height:952})
    assert.equal(frame.sidebar.x,52);assert.equal(frame.sidebar.y,44);assert.equal(frame.sidebar.width,288)
    assert.equal(frame.main.x,340);assert.equal(frame.main.y,44);assert.equal(frame.header.y,0);assert.equal(frame.header.height,44);assert.equal(frame.sidebarHeader.height,52)
    const windowNav=page.getByRole('navigation',{name:'窗口导航',exact:true})
    const back=windowNav.getByRole('button',{name:'后退',exact:true}),forward=windowNav.getByRole('button',{name:'前进',exact:true})
    assert.equal(await back.isDisabled(),true)
    assert.equal(await forward.isDisabled(),true)
    assert.deepEqual(await rail.getByRole('button').evaluateAll(nodes=>nodes.map(node=>node.getAttribute('aria-label'))),['首页','任务','插件','打开个人资料菜单'])
    assert.equal(await rail.getByRole('button',{name:'技能',exact:true}).count(),0)
    const resizer=page.getByRole('separator',{name:'调整侧边栏宽度',exact:true})
    const dragSidebar=async delta=>{const r=await resizer.boundingBox();await page.mouse.move(r.x+2,r.y+80);await page.mouse.down();await page.mouse.move(r.x+2+delta,r.y+80);await page.mouse.up()}
    await dragSidebar(70);assert.equal(Number(await resizer.getAttribute('aria-valuenow')),410)
    await page.reload({waitUntil:'networkidle'});await page.getByText('保留这段历史回答。',{exact:true}).waitFor();assert.equal(Number(await resizer.getAttribute('aria-valuenow')),410)
    await resizer.focus();await page.keyboard.press('Home');assert.equal(Number(await resizer.getAttribute('aria-valuenow')),290)
    await page.keyboard.press('End');assert.equal(Number(await resizer.getAttribute('aria-valuenow')),520)
    await resizer.dblclick();assert.equal(Number(await resizer.getAttribute('aria-valuenow')),340)
    await dragSidebar(1000);assert.equal(Number(await resizer.getAttribute('aria-valuenow')),520)
    await dragSidebar(-380);await page.getByRole('button',{name:'显示侧边栏',exact:true}).waitFor();assert.equal(await page.locator('.sidebar').count(),0)
    await page.getByRole('button',{name:'显示侧边栏',exact:true}).click();await resizer.dblclick();assert.equal(Number(await resizer.getAttribute('aria-valuenow')),340)
    assert.equal(await page.evaluate(()=>localStorage.getItem('sidebar-width')),'340')
    await draft.fill('保留尚未发送的草稿')
    assert.equal(await page.locator('.sidebar').getByRole('navigation',{name:'扩展管理'}).count(),0)
    assert.equal(await page.locator('.sidebar').getByText('定时任务',{exact:true}).count(),0)
    assert.equal(await nav('首页').getAttribute('aria-current'),'page')
    assert.equal(await rail.evaluate(el => el.getBoundingClientRect().left),0)
    assert.equal(await page.locator('.sidebar').evaluate(el => el.getBoundingClientRect().left),52)
    await page.screenshot({path:screenshots+'/projects-desktop.png'})
    await page.getByRole('button',{name:'隐藏侧边栏'}).click()
    await nav('插件').click()
    await page.locator('.integrations-page h1').waitFor()
    assert.equal(await nav('插件').getAttribute('aria-current'),'page')
    assert.equal(await page.locator('.sidebar').count(),0)
    await page.screenshot({path:screenshots+'/plugins-desktop.png'})
    await page.getByRole('button',{name:'显示侧边栏',exact:true}).click(); await page.locator('.sidebar').getByRole('navigation',{name:'自定义',exact:true}).getByRole('button',{name:'技能',exact:true}).click()
    await page.locator('.integrations-page h1').getByText('技能',{exact:true}).waitFor()
    await nav('任务').click()
    await page.getByRole('heading',{name:'每日项目检查',exact:true}).waitFor()
    await back.click()
    await page.getByRole('heading',{name:'技能',exact:true}).waitFor()
    await forward.click()
    await page.getByRole('heading',{name:'每日项目检查',exact:true}).waitFor()
    assert.equal(await forward.isDisabled(),true)
    assert.equal(await nav('任务').getAttribute('aria-current'),'page')
    assert.equal(await page.locator('.composer').isVisible(),false)
    assert.equal(await page.getByRole('button',{name:'恢复 已完成的一次任务'}).isDisabled(),true)
    await page.screenshot({path:screenshots+'/scheduled-desktop.png'})
    await page.getByRole('button',{name:'暂停 每日项目检查'}).click()
    await page.getByRole('button',{name:'恢复 每日项目检查'}).waitFor()
    await page.getByRole('button',{name:'恢复 每日项目检查'}).click()
    await page.getByRole('button',{name:'暂停 每日项目检查'}).waitFor()
    failUpdate = true
    await page.getByRole('button',{name:'暂停 每日项目检查'}).click()
    await page.getByRole('alert').getByText('模拟更新失败').waitFor()
    assert.equal(await page.getByRole('button',{name:'暂停 每日项目检查'}).isEnabled(),true)
    failUpdate = false
    await page.getByRole('button',{name:'暂停 每日项目检查'}).click()
    await page.getByRole('button',{name:'恢复 每日项目检查'}).waitFor()
    assert.equal(await page.getByRole('alert').count(),0)
    await page.getByRole('button',{name:'返回对话'}).click()
    assert.equal(await draft.inputValue(),'保留尚未发送的草稿')
    assert.equal(await page.getByText('保留这段历史回答。',{exact:true}).isVisible(),true)
    if(await page.getByRole('button',{name:'显示侧边栏'}).count()) await page.getByRole('button',{name:'显示侧边栏'}).click()
    await nav('首页').focus(); await page.keyboard.press('Tab')
    assert.equal(await nav('任务').evaluate(el => document.activeElement === el),true)
    await page.keyboard.press('Tab'); assert.equal(await nav('插件').evaluate(el => document.activeElement === el),true)
    await page.keyboard.press('Enter'); await page.locator('.integrations-page h1').waitFor()
    await page.setViewportSize({width:390,height:844})
    await noOverflow()
    await page.screenshot({path:screenshots+'/plugins-mobile.png'})
    await nav('任务').click(); await page.locator('.scheduled-page').waitFor()
    await noOverflow()
    await page.screenshot({path:screenshots+'/scheduled-mobile.png'})
    const beforeCancel = mutations
    page.once('dialog', dialog => dialog.dismiss())
    await page.getByRole('button',{name:'删除 每日项目检查'}).click()
    assert.equal(mutations,beforeCancel)
    assert.equal(await page.getByRole('heading',{name:'每日项目检查',exact:true}).isVisible(),true)
    for (const name of ['每日项目检查','已完成的一次任务']) {
      page.once('dialog', dialog => dialog.accept())
      await page.getByRole('button',{name:'删除 '+name}).click()
      await page.getByRole('heading',{name,exact:true}).waitFor({state:'detached'})
    }
    await page.getByRole('heading',{name:'暂无定时任务'}).waitFor()
    await page.getByRole('button',{name:'在对话中创建'}).click()
    assert.equal(await draft.inputValue(),'保留尚未发送的草稿')
    await nav('首页').click()
    await page.locator('.sidebar').waitFor()
    assert.equal(await rail.isVisible(),true)
    await noOverflow()
    await page.screenshot({path:screenshots+'/projects-mobile.png'})
    await page.getByRole('button',{name:'隐藏侧边栏'}).click()
    await page.reload({waitUntil:'networkidle'})
    await nav('任务').click()
    await page.getByRole('heading',{name:'暂无定时任务'}).waitFor()

    assert.deepEqual(errors,[])
    console.log('PASS: outer navigation, collapsed/mobile access, active state, keyboard, history/draft preservation, scheduled pause/resume/error/cancel/delete/empty state and reload')
  } finally {await browser.close()}
})().catch(error => {console.error(error);process.exitCode=1})
