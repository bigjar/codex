const draftFixture=require('./draft-fixture.cjs')()
// All APIs are fixtures; no business conversations, external services, or models are used.
const {chromium} = require('playwright')
const assert = require('node:assert/strict')
const fs = require('node:fs')

;(async () => {
  const screenshots = process.env.SCREENSHOT_DIR || '/tmp/codex-workbench-plugin-picker-20261009'
  fs.mkdirSync(screenshots, {recursive:true})
  const browser = await chromium.launch({headless:true, ...(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {})})
  try {
    const page = await browser.newPage({viewport:{width:1440,height:1000}})
    const errors = []; page.on('pageerror', e => errors.push(String(e)))
    const options = {workspace_id:'default',isolation:'shared',review:false,acceptance:[]}
    const name = '团队[知识库]\\资料'
    let installed = [
      {id:'contacts',name:'Google Contacts',description:'查询联系人信息',connector:true,kind:'tools',enabled:true,ready:true},
      {id:'knowledge',name,description:'查询团队资料',connector:true,kind:'tools',enabled:true,ready:true},
      {id:'review',name:'代码审查',description:'按技能流程审查代码',connector:false,kind:'skill',enabled:true,ready:true,skills:[{name:'review',description:'审查代码'}]},
      {id:'disabled',name:'已停用服务',connector:true,kind:'tools',enabled:false,ready:true},
      {id:'offline',name:'离线服务',connector:true,kind:'tools',enabled:true,ready:false},
      {id:'local',name:'项目技能',enabled:true,ready:true,local:true},
      {id:'imported',name:'独立技能',enabled:true,ready:true,source:'skill-import'},
    ]
    let failPlugins = false, delayPlugins = false, pluginReads = 0, mutations = 0
    let messages = [], runs = [], requests = []
    await page.addInitScript(() => {localStorage.clear(); localStorage.setItem('agent-thread','plugin-fixture')})
    await page.route('**/api/**', async route => {
 if(await draftFixture(route))return

      const request = route.request(), url = new URL(request.url()), path = url.pathname
      let result = {}, status = 200
      if (path.startsWith('/api/integrations') && request.method() !== 'GET') mutations++
      if (path === '/api/health') result = {model:{provider:'模拟服务',model:'fixture',configured:true}}
      else if (path === '/api/runtime/projects') result = {projects:[{id:'default',name:'langgraph',path:'/tmp/fixture',available:true},{id:'other',name:'另一项目',path:'/tmp/other',available:true}]}
      else if (path === '/api/runtime/options') result = {workspaces:[{id:'default',path:'/tmp/fixture'},{id:'other',path:'/tmp/other'}],profiles:{},models:{roles:{}}}
      else if (path === '/api/runtime/memories') result = {memories:[]}
      else if (path === '/api/threads') result = {threads:[{id:'plugin-fixture',title:'插件选择测试',workspace_id:'default'}]}
      else if (path.startsWith('/api/threads/')) result = {thread:{id:path.split('/').pop(),title:'插件选择测试',workspace_id:'default'},messages,memory:{summary_count:0},run_options:options}
      else if (path === '/api/scheduled-tasks') result = {tasks:[]}
      else if (path === '/api/runs') result = {runs}
      else if (path === '/api/runs/stream') {
        const data = request.postDataJSON(); requests.push(data)
        messages.push({id:messages.length+1,role:'user',content:data.prompt},{id:messages.length+2,role:'assistant',content:'已收到插件引用。'})
        const events = [{kind:'run_started',run_id:`plugin-run-${requests.length}`,thread_id:data.thread_id,execution_mode:data.execution_mode},
          {kind:'run_complete',run_id:`plugin-run-${requests.length}`,thread_id:data.thread_id,message_id:messages.length,result:'已收到插件引用。',elapsed_ms:1}]
        await route.fulfill({contentType:'application/x-ndjson',body:events.map(e=>JSON.stringify(e)).join('\n')+'\n'}); return
      } else if (path === '/api/integrations/plugins') {
        pluginReads++
        if (delayPlugins) await new Promise(resolve=>setTimeout(resolve,400))
        if (failPlugins) {status=503;result={detail:'插件列表暂时不可用'}}
        else result = {installed:installed.map(p=>({...p,enabled:url.searchParams.get('workspace_id')==='other' && p.id==='contacts' ? false : p.enabled})),catalog:[],errors:[]}
      } else if (path === '/api/integrations/connectors') result = {connectors:[]}
      else if (path === '/api/integrations/skills') result = {skills:[],errors:[]}
      await route.fulfill({status,json:result})
    })
    await page.goto(process.env.TEST_BASE_URL || 'http://127.0.0.1:8775/',{waitUntil:'networkidle'})
    const draft = page.getByLabel('描述你想完成的任务')
    const add = page.getByRole('button',{name:'添加内容',exact:true})
    const picker = page.getByRole('dialog',{name:'添加内容',exact:true})
    const selected = page.getByLabel('已选择的插件', {exact:true})
    const choose = plugin => picker.getByRole('button',{name:'选择插件：'+plugin,exact:true})
    const send = page.getByRole('button',{name:'发送任务',exact:true})
    const select = async plugin => {await add.click();await choose(plugin).click()}
    await draft.fill('请帮我查找联系人')
    delayPlugins = true
    await add.click()
    await picker.getByText('正在加载插件…',{exact:true}).waitFor()
    await choose('Google Contacts').waitFor()
    delayPlugins = false
    assert.equal(await page.getByLabel('搜索插件').evaluate(el=>el===document.activeElement),true)
    assert.equal(await choose('已停用服务').isDisabled(),true)
    assert.equal(await choose('离线服务').isDisabled(),true)
    assert.equal(await choose('项目技能').count(),0)
    assert.equal(await choose('独立技能').count(),0)
    await page.screenshot({path:screenshots+'/picker-desktop.png'})
    await page.getByLabel('搜索插件').fill('不存在')
    await picker.getByText('没有匹配的插件',{exact:true}).waitFor()
    await page.getByLabel('搜索插件').fill('联系人')
    assert.equal(await picker.locator('.plugin-picker-list > button').count(),1)
    await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter')
    await picker.waitFor({state:'hidden'})
    assert.equal(await selected.locator('.plugin-mention').count(),1)
    assert.equal(await draft.inputValue(),'请帮我查找联系人')
    assert.equal(await draft.evaluate(el=>el===document.activeElement),true)
    await select('Google Contacts')
    assert.equal(await selected.locator('.plugin-mention').count(),1)
    await select(name)
    assert.equal(await selected.locator('.plugin-mention').count(),2)
    await page.screenshot({path:screenshots+'/selected-desktop.png'})
    await add.click(); await picker.getByRole('button',{name:'管理插件',exact:true}).click()
    await page.getByRole('button',{name:'返回对话',exact:true}).click()
    await send.waitFor()
    assert.equal(await draft.inputValue(),'请帮我查找联系人')
    assert.equal(await selected.locator('.plugin-mention').count(),2)
    await selected.getByRole('button',{name:'移除插件：'+name,exact:true}).click()
    assert.equal(await selected.locator('.plugin-mention').count(),1)
    await select(name)
    await add.click(); await page.keyboard.press('Escape')
    await picker.waitFor({state:'hidden'})
    assert.equal(await add.evaluate(el=>el===document.activeElement),true)
    await add.click(); await draft.click(); await picker.waitFor({state:'hidden'})
    const reads = pluginReads
    await draft.evaluate(el=>el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,isComposing:true})))
    assert.equal(requests.length,0)
    await draft.press('Shift+Enter')
    assert.equal(await draft.inputValue(),'请帮我查找联系人\n')
    await draft.press('Enter')
    await page.getByText('已收到插件引用。',{exact:true}).waitFor()
    assert.equal(requests.length,1)
    assert.equal(requests[0].prompt,'请帮我查找联系人\n\n使用插件：[Google Contacts](plugin://contacts) [团队\\[知识库\\]\\\\资料](plugin://knowledge)')
    assert.equal(requests[0].permission_mode,'workspace-write')
    assert.equal(requests[0].workspace_id,'default')
    assert.equal(requests[0].execution_mode,'ptc')
    await selected.waitFor({state:'hidden'})
    assert.equal(await selected.count(),0)
    assert.equal(await draft.inputValue(),'')
    assert.equal(await page.locator('.user-message .plugin-mention').count(),2)
    assert.equal(await page.locator('.user-message .plugin-mention').last().innerText(),name)
    assert.equal(await page.locator('.user-message a').count(),0)
    await page.reload({waitUntil:'networkidle'})
    assert.equal(await page.locator('.user-message .plugin-mention').count(),2)
    await draft.fill('下一条任务')
    await select('Google Contacts')
    installed.find(p=>p.id==='contacts').enabled=false
    await add.click(); await choose('Google Contacts').waitFor()
    assert.equal(await choose('Google Contacts').isDisabled(),true)
    assert.equal(await send.isDisabled(),true)
    await draft.click(); await draft.press('Enter')
    assert.equal(requests.length,1)
    await selected.getByRole('button',{name:'移除插件：Google Contacts',exact:true}).click()
    assert.equal(await send.isEnabled(),true)
    installed.find(p=>p.id==='contacts').enabled=true
    failPlugins=true
    await add.click(); await picker.getByRole('alert').getByText('插件列表暂时不可用').waitFor()
    failPlugins=false
    await picker.getByRole('button',{name:'重试',exact:true}).click()
    await choose('Google Contacts').click()
    assert.equal(await selected.locator('.plugin-mention').count(),1)
    // Switching projects clears project-specific selections and applies effective overrides.
    await page.getByRole('button',{name:'在 另一项目 新建任务',exact:true}).click()
    assert.equal(await selected.count(),0)
    assert.equal(await draft.inputValue(),'')
    await add.click(); await choose('Google Contacts').waitFor()
    assert.equal(await choose('Google Contacts').isDisabled(),true)
    await page.keyboard.press('Escape')
    installed=[]
    await add.click(); await picker.getByText('暂无已安装的插件',{exact:true}).waitFor()
    await page.keyboard.press('Escape')
    installed=[{id:'contacts',name:'Google Contacts',description:'查询联系人信息',enabled:true,ready:true}]
    await page.getByRole('button',{name:'在 langgraph 新建任务',exact:true}).click()
    await page.setViewportSize({width:390,height:844})
    await draft.fill('请帮我查找联系人')
    await add.click(); await choose('Google Contacts').waitFor()
    const bounds = await picker.boundingBox()
    assert.ok(bounds.x>=0 && bounds.x+bounds.width<=390 && bounds.y>=0)
    await page.screenshot({path:screenshots+'/picker-mobile.png'})
    await choose('Google Contacts').click()
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    assert.ok((await page.locator('.workspace-header').boundingBox()).y>=0,'selection must preserve the page position')
    await page.screenshot({path:screenshots+'/selected-mobile.png'})
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    assert.equal(mutations,0)
    assert.ok(pluginReads>reads)
    assert.deepEqual(errors,[])
    console.log('Plugin picker browser checks passed: search, references, draft, send/history, permissions, states, keyboard, project isolation, mobile.')
  } finally {await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
