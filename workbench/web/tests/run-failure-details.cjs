const draftFixture=require('./draft-fixture.cjs')()
const { chromium } = require('playwright')
const assert = require('node:assert/strict')

;(async () => {
  const browser = await chromium.launch({headless:true,...(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {})})
  try {
    const page = await browser.newPage({viewport:{width:1200,height:900}})
    const errors = []; page.on('pageerror',error=>errors.push(String(error)))
    await page.addInitScript(()=>localStorage.setItem('agent-thread','failure-details'))
    const messages = []; let attempt = 0
    await page.route('**/api/**', async route => {
 if(await draftFixture(route))return

      const url = new URL(route.request().url()); let data = {}
      if(url.pathname === '/api/runs/stream') {
        attempt++
        const events = [
          {kind:'run_started',run_id:`failure-${attempt}`,thread_id:'failure-details',at_ms:0},
          {kind:'agent_round_started',round:1,at_ms:10},
          {kind:'model_delta',text:'先查看当前页面。',at_ms:20},
          {kind:'status',label:'先查看当前页面。',at_ms:30},
          {kind:'tool_call',tool:'browser_snapshot',call_id:'snapshot',arguments:{},at_ms:1000},
          {kind:'tool_output_delta',tool:'browser_snapshot',call_id:'snapshot',text:'Saved browser state before provider timeout',at_ms:2000},
          {kind:'tool_result',tool:'browser_snapshot',call_id:'snapshot',ok:true,at_ms:2000},
          {kind:'tool_call',tool:'run_code',call_id:'outer',arguments:{code:'result = call_tool(...)'},at_ms:2100},
          {kind:'tool_output_delta',tool:'run_code',call_id:'outer',text:JSON.stringify({ok:false,error:'result 超过40000字符限制'}),at_ms:2200},
          {kind:'tool_result',tool:'run_code',call_id:'outer',ok:false,at_ms:2200},
          {kind:'error',message:'Model provider timed out',at_ms:150000},
        ]
        if(attempt===3){events.splice(events.findIndex(e=>e.kind==='tool_output_delta'&&e.call_id==='outer'),2);events.at(-1).message='任务已取消'}
        const trace = {events,notes:[],tools:[],outputs:[]}
        if(attempt===4){await route.fulfill({contentType:'application/x-ndjson',body:events.map(event=>JSON.stringify(event)).join('\n')+'\n'});return}
        const message = {id:100+attempt,role:'assistant',content:attempt===3?'任务已取消':'Run failed: model provider timed out',elapsed_ms:150000,run_trace:trace}
        messages.push(message)
        // First reproduce old servers' missing terminal trace. The second
        // exercises the new persisted trace; neither should need a reload.
        const terminal = {kind:'run_complete',status:attempt===3?'cancelled':'failed',thread_id:'failure-details',message_id:message.id,result:message.content,elapsed_ms:150000,...(attempt>=2 ? {run_trace:trace} : {})}
        await route.fulfill({contentType:'application/x-ndjson',body:[...events,terminal].map(event=>JSON.stringify(event)).join('\n')+'\n'})
        return
      }
      if(url.pathname==='/api/runs/failure-4/events'){await route.fulfill({status:404,json:{detail:'fixture connection lost'}});return}
      if(url.pathname==='/api/threads')data={threads:[{id:'failure-details',title:'Failure details',workspace_id:'default'}]}
      else if(url.pathname==='/api/threads/failure-details')data={thread:{id:'failure-details',title:'Failure details'},messages,memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[]}}
      else if(url.pathname==='/api/health')data={model:{model:'fixture',configured:true}}
      else if(url.pathname==='/api/runtime/projects')data={projects:[{id:'default',name:'fixture',path:'/tmp/fixture'}]}
      else if(url.pathname==='/api/runtime/options')data={workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}}
      else if(url.pathname==='/api/runtime/memories')data={memories:[]}
      else if(url.pathname==='/api/scheduled-tasks')data={tasks:[]}
      else if(url.pathname==='/api/runs')data={runs:[]}
      await route.fulfill({json:data})
    })
    await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
    for(let index=0;index<3;index++) {
      await page.getByLabel('描述你想完成的任务').fill(`failure attempt ${index}`)
      await page.getByRole('button',{name:'发送任务',exact:true}).click()
      const message = page.locator('.assistant-message--history').nth(index)
      await message.locator('.conversation-final').getByText(index===2?'任务已取消':'Run failed: model provider timed out',{exact:true}).waitFor()
      const timeline=message.locator('.conversation-segments')
      assert.equal(await timeline.getByText('先查看当前页面。',{exact:true}).count(),1)
      assert.notEqual(await message.locator('.run-details').getAttribute('open'),null,'failed/cancelled activity must not silently collapse')
      await timeline.locator('.conversation-activity > summary').click()
      if(index<2)await timeline.getByText('result 超过40000字符限制',{exact:true}).waitFor()
      else await timeline.getByText('已停止',{exact:true}).first().waitFor()
      await timeline.getByText('查看页面',{exact:true}).click()
      assert.match(await timeline.locator('pre').innerText(),/Saved browser state/)
      assert.equal(await page.locator('.assistant-message--live').count(),0)
      assert.equal(await message.locator('.run-details > summary').textContent(),'用时 2 分钟 30 秒')
      assert.equal(await message.locator('.run-details > summary').isVisible(),false,'interrupted chat keeps its process visible without a collapse toggle')
      await message.locator('.run-diagnostics > summary').click()
      await message.locator('.run-diagnostics').getByText(index===2?'任务已取消':'Model provider timed out',{exact:true}).waitFor()
      assert.equal(await message.getByText('这轮没有保存可展示的运行详情。',{exact:true}).count(),0)
      assert.equal(await message.locator('.operation-details pre').count(),1,'tool evidence is rendered only once')
      await message.locator('.run-details').evaluate(n=>{n.open=false})
      await timeline.getByText('先查看当前页面。',{exact:true}).waitFor()
      await message.locator('.conversation-final').getByText(index===2?'任务已取消':'Run failed: model provider timed out',{exact:true}).waitFor()
    }
    // The restored browser is intentionally polling; wait for the saved turn.
    await page.reload({waitUntil:'domcontentloaded'})
    const restored = page.locator('.assistant-message--history').nth(0)
    await restored.locator('.conversation-final').getByText('Run failed: model provider timed out',{exact:true}).waitFor()
    assert.notEqual(await restored.locator('.run-details').getAttribute('open'),null)
    await restored.locator('.conversation-activity > summary').click()
    await restored.getByText('查看页面',{exact:true}).click()
    assert.match(await restored.locator('.operation-details pre').innerText(),/Saved browser state/)
    await page.getByLabel('描述你想完成的任务').fill('stream interruption without a terminal result')
    await page.getByRole('button',{name:'发送任务',exact:true}).click()
    const interrupted=page.locator('.assistant-message--live')
    await interrupted.locator('.error-box').getByText(/运行记录不存在/).waitFor()
    assert.equal(await interrupted.locator('.conversation-final').count(),0,'commentary cannot masquerade as a final result')
    await interrupted.getByText('先查看当前页面。',{exact:true}).waitFor()
    assert.notEqual(await interrupted.locator('.run-details').getAttribute('open'),null)
    await interrupted.locator('.conversation-activity > summary').click()
    await interrupted.getByText('查看页面',{exact:true}).click()
    assert.match(await interrupted.locator('.operation-details pre').innerText(),/Saved browser state/)
    assert.deepEqual(errors,[])
    console.log('PASS: failed/cancelled turns with/without terminal trace keep readable activity, one copy of raw tool evidence, error/duration, independent result and reload recovery')
  } finally { await browser.close() }
})().catch(error=>{console.error(error);process.exitCode=1})
