const {workspaceAction}=require('./ui-navigation.cjs')
const draftFixture=require('./draft-fixture.cjs')()
const {chromium} = require('playwright')
const assert = require('node:assert/strict')

;(async()=>{
  const browser = await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
  try {
    const page = await browser.newPage({viewport:{width:1200,height:900}})
    page.setDefaultTimeout(12000)
    const errors = []; page.on('pageerror',error=>{errors.push(String(error));console.error(error)})
    const saved = []
    await page.addInitScript(()=>{
      localStorage.setItem('agent-thread','segments')
      const original = window.fetch
      window.fetch = (input,init)=>input==='/api/runs/stream'
        ? Promise.resolve(new Response(new ReadableStream({start(controller){window.testStream=controller}}),{headers:{'Content-Type':'application/x-ndjson'}}))
        : original(input,init)
    })
    await page.route('**/api/**',async route=>{
 if(await draftFixture(route))return

      const url=new URL(route.request().url());let data={}
      if(url.pathname==='/api/threads')data={threads:[{id:'segments',title:'分段交互',workspace_id:'default'}]}
      else if(url.pathname==='/api/threads/segments')data={thread:{id:'segments',title:'分段交互'},messages:saved,memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[]}}
      else if(url.pathname==='/api/health')data={model:{model:'fixture',configured:true}}
      else if(url.pathname==='/api/runtime/projects')data={projects:[{id:'default',name:'fixture',path:'/tmp/fixture'}]}
      else if(url.pathname==='/api/runtime/options')data={workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}}
      else if(url.pathname==='/api/runtime/memories')data={memories:[]}
      else if(url.pathname==='/api/scheduled-tasks')data={tasks:[]}
      else if(url.pathname==='/api/runs')data={runs:[]}
      await route.fulfill({json:data})
    })
    await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
    assert.equal(await page.getByRole('scrollbar',{name:'对话滚动位置'}).count(),0)
    await page.getByLabel('描述你想完成的任务').fill('打开网页并搜索玉观音')
    await page.getByRole('button',{name:'发送任务',exact:true}).click()
    await page.waitForFunction(()=>Boolean(window.testStream))
    let seq=0,runKey='seg-run'; const events=[]
    const emit=async values=>{
      const batch=values.map(value=>({run_id:runKey,thread_id:'segments',at_ms:seq*100,seq:seq++,...value}))
      events.push(...batch)
      await page.evaluate(batch=>window.testStream.enqueue(new TextEncoder().encode(batch.map(event=>JSON.stringify(event)).join('\n')+'\n')),batch)
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
      return batch
    }
    const live=page.locator('.assistant-message--live .conversation-segments')
    await emit([{kind:'agent_round_started',round:1},{kind:'assistant_message_started',item_id:'intro',turn_id:'turn',phase:'commentary'},{kind:'assistant_message_delta',item_id:'intro',turn_id:'turn',text:'我会先打开'}])
    await live.getByText('我会先打开',{exact:true}).waitFor()
    const originalNode=await live.locator('[data-segment-id="message:turn:intro"]').elementHandle()
    const deltas=await emit([{kind:'assistant_message_delta',item_id:'intro',turn_id:'turn',text:'页面，再搜索。'},{kind:'model_delta',item_id:'intro',text:'旧兼容事件不能重复显示'},{kind:'assistant_message_completed',item_id:'intro',turn_id:'turn',phase:'commentary',text:'我会先打开页面，再搜索。'},{kind:'tool_call',call_id:'open',tool:'browser_navigate',arguments:{url:'https://www.bilibili.com/'}}])
    assert.equal(await originalNode.evaluate(node=>node===document.querySelector('[data-segment-id="message:turn:intro"]')),true)
    await live.locator('.conversation-activity > summary').getByText('正在使用浏览器',{exact:true}).waitFor()
    await live.getByRole('timer').waitFor({state:'visible'})
    assert.equal(await live.locator('.conversation-operation').count(),0,'calls stay unmounted until the activity is expanded')
    await live.locator('.conversation-activity > summary').click()
    await live.getByText('打开网页',{exact:true}).waitFor()
    assert.equal(await live.getByText('执行中',{exact:true}).count(),1)
    await page.evaluate(batch=>window.testStream.enqueue(new TextEncoder().encode(batch.map(event=>JSON.stringify(event)).join('\n')+'\n')),deltas)
    await emit([{kind:'approval_required',call_id:'open'},{kind:'assistant_message_delta',item_id:'child',turn_id:'child-turn',agent_id:'agent-child',text:'子任务文字不混入主对话'}])
    await live.locator('.operation-status').getByText('等待确认',{exact:true}).waitFor()
    await live.getByText('打开网页',{exact:true}).click()
    await emit([{kind:'approval_resolved',call_id:'open',approved:true},{kind:'tool_output_delta',call_id:'open',text:'标题：哔哩哔哩'},{kind:'tool_result',call_id:'open',ok:true},{kind:'agent_round_started',round:2}])
    await live.getByText('已完成',{exact:true}).waitFor()
    assert.match(await live.locator('.operation-details pre').innerText(),/哔哩哔哩/)
    await live.getByText('我会先打开页面，再搜索。',{exact:true}).waitFor()
    assert.equal(await live.getByText('旧兼容事件不能重复显示').count(),0)
    assert.equal(await live.getByText('子任务文字不混入主对话').count(),0)
    await emit([{kind:'tool_call',call_id:'envelope',tool:'run_code',arguments:{code:'PRIVATE_PTC_CODE'}},{kind:'tool_call',call_id:'read',tool:'read_file',arguments:{path:'PRIVATE_PATH'}},{kind:'tool_result',call_id:'read',ok:true},{kind:'tool_call',call_id:'command',tool:'run_command',arguments:{command:'PRIVATE_COMMAND'}},{kind:'tool_result',call_id:'command',ok:true},{kind:'tool_result',call_id:'envelope',ok:true}])
    assert.equal(await live.locator('.conversation-activity').count(),1)
    await live.locator('.conversation-activity > summary').getByText('使用了浏览器，读取了文件，运行了命令',{exact:true}).waitFor()
    assert.doesNotMatch(await live.innerText(),/PRIVATE_COMMAND|PRIVATE_PATH|PRIVATE_PTC_CODE/)
    if(process.env.ACTIVITY_SCREENSHOT_PATH){await live.locator('.conversation-activity > summary').click();await live.screenshot({path:process.env.ACTIVITY_SCREENSHOT_PATH});await live.locator('.conversation-activity > summary').click()}
    if(process.env.SCREENSHOT_PATH) {
      await live.getByText('打开网页',{exact:true}).click()
      await page.screenshot({path:process.env.SCREENSHOT_PATH})
    }
    // Expanding the old tool output now overflows the shorter conversation
    // viewport. Finish that reading phase through the real follow-bottom UI
    // before checking automatic following of newly streamed text.
    const readingBounds=await page.locator('.conversation').boundingBox()
    await page.mouse.move(readingBounds.x+8,readingBounds.y+80)
    await page.mouse.wheel(0,1)
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
    if(await page.locator('.conversation').evaluate(node=>node.scrollHeight-node.scrollTop-node.clientHeight>=64)){
      await page.getByRole('button',{name:'返回底部',exact:true}).click()
      await page.waitForFunction(()=>{const c=document.querySelector('.conversation');return c.scrollHeight-c.scrollTop-c.clientHeight<2})
    }
    const longText=Array.from({length:65},(_,i)=>`进度段落 ${i+1}。`).join('\n\n')
    await page.evaluate(()=>{
      window.progressPaints=[]
      window.progressObserver=new MutationObserver(()=>{
        const text=document.querySelector('[data-segment-id="message:turn:progress"] .markdown-message')?.textContent
        if(text)window.progressPaints.push(text)
      })
      window.progressObserver.observe(document.querySelector('.assistant-message--live'),{childList:true,characterData:true,subtree:true})
    })
    await emit([{kind:'assistant_message_started',item_id:'progress',turn_id:'turn',phase:'commentary'},{kind:'assistant_message_delta',item_id:'progress',turn_id:'turn',text:longText}])
    await live.getByText('进度段落 65。',{exact:true}).waitFor()
    const progressPaints=await page.evaluate(()=>{window.progressObserver.disconnect();return window.progressPaints})
    assert.ok(progressPaints.some(text=>text.includes('进度段落 1。')&&!text.includes('进度段落 65。')),'a burst must be visible before all its text has arrived on screen')
    await page.waitForFunction(()=>{const c=document.querySelector('.conversation');return c.scrollHeight-c.scrollTop-c.clientHeight<65})
    const rail=page.getByRole('scrollbar',{name:'对话滚动位置'})
    await rail.waitFor()
    assert.equal(await page.locator('.conversation').evaluate(node=>node.offsetWidth-node.clientWidth),0)
    const railBounds=await rail.boundingBox()
    const textBounds=await page.locator('.conversation-content').boundingBox()
    assert.ok(railBounds.x+railBounds.width<=textBounds.x,'left rail must not cover message text')
    await rail.press('Home')
    await page.waitForFunction(()=>document.querySelector('.conversation').scrollTop===0)
    await rail.press('PageDown')
    await page.waitForFunction(()=>document.querySelector('.conversation').scrollTop>100)
    await rail.press('Home')
    await page.waitForFunction(()=>document.querySelector('.conversation').scrollTop===0)
    await page.mouse.move(railBounds.x+railBounds.width/2,railBounds.y+2)
    await page.mouse.down()
    await page.mouse.move(railBounds.x+railBounds.width/2,railBounds.y+railBounds.height-2,{steps:8})
    await page.mouse.up()
    await page.waitForFunction(()=>{const c=document.querySelector('.conversation');return c.scrollHeight-c.scrollTop-c.clientHeight<2})
    await rail.press('Home')
    await page.waitForFunction(()=>document.querySelector('.conversation').scrollTop===0)
    await page.mouse.move(railBounds.x+railBounds.width/2,railBounds.y+railBounds.height/2)
    await page.mouse.wheel(0,180)
    await page.waitForFunction(()=>document.querySelector('.conversation').scrollTop>=180)
    await rail.press('End')
    await page.waitForFunction(()=>{const c=document.querySelector('.conversation');return c.scrollHeight-c.scrollTop-c.clientHeight<2})
    if(process.env.SCROLLBAR_SCREENSHOT_PATH) {
      await workspaceAction(page,'浏览器')
      await rail.evaluate(node=>node.blur())
      await page.mouse.move(100,30)
      await page.waitForFunction(()=>document.querySelector('.conversation-scrollbar')?.getAttribute('aria-valuetext')==='100%')
      await page.screenshot({path:process.env.SCROLLBAR_SCREENSHOT_PATH})
    }
    await page.locator('.conversation').evaluate(node=>{node.scrollTop=0;node.dispatchEvent(new Event('scroll'))})
    await page.getByRole('button',{name:'返回底部',exact:true}).waitFor()
    await emit([{kind:'assistant_message_delta',item_id:'progress',turn_id:'turn',text:'\n\n新增进度不能抢走阅读位置。'}])
    assert.equal(await page.locator('.conversation').evaluate(node=>node.scrollTop),0)
    await page.getByRole('button',{name:'返回底部',exact:true}).click()
    await page.waitForFunction(()=>{const c=document.querySelector('.conversation');return c.scrollHeight-c.scrollTop-c.clientHeight<65})
    await emit([{kind:'assistant_message_completed',item_id:'progress',turn_id:'turn',phase:'commentary',text:longText},{kind:'assistant_message_started',item_id:'answer',turn_id:'turn',phase:'final_answer',at_ms:4500},{kind:'assistant_message_delta',item_id:'answer',turn_id:'turn',text:'已播放',at_ms:4600}])
    await live.getByText('已播放',{exact:true}).waitFor()
    assert.equal(await live.getByRole('timer').count(),0)
    assert.equal(await live.locator('.run-details > summary').innerText(),'用时 4 秒')
    assert.equal(await live.locator('.run-details').getAttribute('open'),null)
    assert.equal(await live.getByText('我会先打开页面，再搜索。',{exact:true}).count(),0)
    await emit([{kind:'assistant_message_delta',item_id:'answer',turn_id:'turn',text:'第一个视频。',at_ms:8900},{kind:'assistant_message_completed',item_id:'answer',turn_id:'turn',phase:'final_answer',text:'已播放第一个视频。',at_ms:9000},{kind:'model_token',text:'已播放第一个视频。',at_ms:9000}])
    assert.equal(await live.locator('.run-details > summary').innerText(),'用时 4 秒')
    const trace={events:[...events],notes:[],tools:[],outputs:[]}
    saved.push({id:20,role:'assistant',content:'已播放第一个视频。',elapsed_ms:10000,run_trace:trace})
    await emit([{kind:'run_complete',message_id:20,result:'已播放第一个视频。',status:'completed',elapsed_ms:10000,run_trace:trace}])
    await page.evaluate(()=>window.testStream.close())
    const history=page.locator('.assistant-message--history .conversation-segments')
    await history.waitFor()
    assert.equal(await history.getByText('已播放第一个视频。',{exact:true}).count(),1)
    assert.equal(await history.locator('.run-details').getAttribute('open'),null)
    assert.equal(await history.locator('.conversation-process').count(),0)
    assert.equal(await history.locator('.conversation-final').innerText(),'已播放第一个视频。')
    assert.equal(await history.locator('.run-details > summary').innerText(),'用时 4 秒')
    if(process.env.COMPLETED_SCREENSHOT_PATH){await workspaceAction(page,'浏览器');await history.getByText('已播放第一个视频。',{exact:true}).waitFor();await page.screenshot({path:process.env.COMPLETED_SCREENSHOT_PATH});await workspaceAction(page,'浏览器')}
    await page.reload({waitUntil:'domcontentloaded'})
    await history.getByText('已播放第一个视频。',{exact:true}).waitFor()
    assert.equal(await history.getByText('已播放第一个视频。',{exact:true}).count(),1)
    assert.equal(await history.locator('.run-details > summary').innerText(),'用时 4 秒')
    assert.equal(await history.locator('.run-details').getAttribute('open'),null)
    await history.locator('.run-details > summary').click()
    await history.getByText('我会先打开页面，再搜索。',{exact:true}).waitFor()
    // A restored browser polls continuously; await content readiness, then hide
    // that preserved tool before testing the narrow conversation scrollbar.
    await page.getByRole('complementary',{name:'工作台浏览器'}).waitFor()
    await workspaceAction(page,'浏览器')
    await page.setViewportSize({width:390,height:844})
    await rail.press('Home')
    await page.waitForFunction(()=>document.querySelector('.conversation').scrollTop===0)
    // Explicit scrollbar navigation must interrupt a fresh disclosure anchor,
    // even though the rail is a sibling of the viewport. Dispatch in the same
    // frame to exercise the full 350ms anchor window deterministically.
    await page.evaluate(()=>{const s=document.querySelector('.assistant-message--history .run-details > summary');if(s.closest('details').open)s.click();s.click();const rail=document.querySelector('[role=scrollbar]');rail.focus({preventScroll:true});rail.dispatchEvent(new KeyboardEvent('keydown',{key:'End',bubbles:true,cancelable:true}))})
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
    await page.waitForFunction(()=>{const c=document.querySelector('.conversation');return c.scrollHeight-c.scrollTop-c.clientHeight<2}).catch(async error=>{console.error('Narrow End diagnostic',await page.evaluate(()=>{const c=document.querySelector('.conversation'),r=document.querySelector('[role=scrollbar]');return{top:c.scrollTop,height:c.scrollHeight,client:c.clientHeight,rail:r?.outerHTML,focused:document.activeElement?.outerHTML,composer:document.querySelector('.composer').getBoundingClientRect().toJSON()}}));throw error})
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    // A deliberate expansion survives live -> history, while a reload returns
    // to the completed-turn default. No database record stores this UI choice.
    await page.setViewportSize({width:1200,height:900})
    await page.getByLabel('描述你想完成的任务').fill('explicit expansion')
    await page.getByRole('button',{name:'发送任务',exact:true}).click()
    await page.waitForFunction(()=>Boolean(window.testStream))
    runKey='manual-run';seq=0;events.length=0
    await emit([{kind:'assistant_message_completed',item_id:'intro-2',phase:'commentary',text:'手动展开时应保留这段过程'},{kind:'tool_call',call_id:'second',tool:'run_command',arguments:{command:'PRIVATE_SECOND_COMMAND'}},{kind:'tool_result',call_id:'second',ok:true},{kind:'assistant_message_delta',item_id:'answer-2',phase:'final_answer',text:'第二轮'}])
    await live.getByText('第二轮',{exact:true}).waitFor()
    assert.equal(await live.locator('.run-details').getAttribute('open'),null)
    await live.locator('.run-details > summary').click()
    await live.getByText('手动展开时应保留这段过程',{exact:true}).waitFor()
    await emit([{kind:'assistant_message_delta',item_id:'answer-2',phase:'final_answer',text:'完成'},{kind:'assistant_message_completed',item_id:'answer-2',phase:'final_answer',text:'第二轮完成'}])
    assert.notEqual(await live.locator('.run-details').getAttribute('open'),null)
    const manualTrace={events:[...events],notes:[],tools:[],outputs:[]}
    saved.push({id:21,run_id:runKey,role:'assistant',content:'第二轮完成',elapsed_ms:2000,run_trace:manualTrace})
    await emit([{kind:'run_complete',message_id:21,result:'第二轮完成',status:'completed',run_trace:manualTrace}])
    await page.evaluate(()=>window.testStream.close())
    const manual=page.locator('.assistant-message--history').nth(1)
    await manual.getByText('第二轮完成',{exact:true}).waitFor()
    assert.notEqual(await manual.locator('.run-details').getAttribute('open'),null)
    assert.doesNotMatch(await manual.innerText(),/PRIVATE_SECOND_COMMAND/)
    await manual.locator('.conversation-activity > summary').click()
    await manual.getByText('执行命令',{exact:true}).click()
    assert.match(await manual.locator('.operation-details pre').innerText(),/PRIVATE_SECOND_COMMAND/)
    await page.reload({waitUntil:'domcontentloaded'})
    await manual.getByText('第二轮完成',{exact:true}).waitFor()
    assert.equal(await manual.locator('.run-details').getAttribute('open'),null)
    assert.deepEqual(errors,[])
    console.log('PASS: stable streaming/replay, grouped private command details, final-start auto-collapse, manual live/history override and reload default, output preservation, scrollbar/follow and mobile layout')
  } finally {await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
