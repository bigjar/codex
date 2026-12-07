const draftFixture=require('./draft-fixture.cjs')()
const { chromium } = require('playwright')
const assert = require('node:assert/strict')
const content = [
  '## 核心功能', '', '**加粗说明** 与 `inline_code`。', '',
  '1. 第一项', '2. 第二项', '', '- 普通列表', '- [x] 已验证', '',
  '> 引用内容', '', '```go', 'fmt.Println("<safe>")', '```', '',
  '| 名称 | 说明 |', '| --- | --- |', '| SIP | 语音服务 |', '',
  '[文档](https://example.com/docs)', '', '[危险](javascript:alert(1))', '',
  '<script>window.markdownUnsafe=true</script>', '<img src=x onerror="window.markdownUnsafe=true">',
].join('\n')
;(async () => {
  const browser = await chromium.launch({headless:true,...(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {})})
  try {
    const page = await browser.newPage({viewport:{width:1100,height:900}})
    const errors=[]; page.on('pageerror',e=>errors.push(String(e)))
    await page.addInitScript(()=>{
      localStorage.setItem('agent-thread','markdown-fixture')
      const original=window.fetch
      window.fetch=(input,init)=>{
        if(input==='/api/runs/stream') return Promise.resolve(new Response(new ReadableStream({start(controller){
          controller.enqueue(new TextEncoder().encode(JSON.stringify({kind:'model_delta',text:'## 实时标题\n\n**实时粗体**\n\n```go\npartial()'})+'\n'))
        }}),{headers:{'Content-Type':'application/x-ndjson','X-Workbench-Run-Id':'markdown-run'}}))
        return original(input,init)
      }
    })
    await page.route('**/api/**', async route=>{
 if(await draftFixture(route))return

      const url=new URL(route.request().url()); let data={}
      if(url.pathname==='/api/threads') data={threads:[{id:'markdown-fixture',title:'Markdown 渲染验收',workspace_id:'default'}]}
      else if(url.pathname==='/api/threads/markdown-fixture') data={thread:{id:'markdown-fixture',title:'Markdown 渲染验收'},messages:[{id:1,role:'assistant',content}],memory:{summary_count:0},run_options:{workspace_id:'default',isolation:'shared',review:false,acceptance:[]}}
      else if(url.pathname==='/api/health') data={model:{model:'fixture',configured:true}}
      else if(url.pathname==='/api/runtime/projects') data={projects:[{id:'default',name:'fixture',path:'/tmp/fixture'}]}
      else if(url.pathname==='/api/runtime/options') data={workspaces:[{id:'default',path:'/tmp/fixture'}],profiles:{},models:{roles:{}}}
      else if(url.pathname==='/api/runtime/memories') data={memories:[]}
      else if(url.pathname==='/api/scheduled-tasks') data={tasks:[]}
      else if(url.pathname==='/api/runs') data={runs:[]}
      else if(url.pathname==='/api/runs/stream') return route.fulfill({contentType:'application/x-ndjson',body:JSON.stringify({kind:'model_delta',text:'## 实时标题\n\n**实时粗体**\n\n```go\npartial()'})+'\n'})
      await route.fulfill({json:data})
    })
    await page.goto(process.env.TEST_BASE_URL || 'http://127.0.0.1:5174/',{waitUntil:'networkidle'})
    const history=page.locator('.assistant-message--history .markdown-message')
    await history.locator('h2').waitFor()
    assert.equal(await history.locator('h2').innerText(),'核心功能')
    assert.equal(await history.locator('strong').innerText(),'加粗说明')
    assert.equal(await history.locator('ol > li').count(),2)
    assert.equal(await history.locator('table tbody tr').count(),1)
    assert.equal(await history.locator('pre code').innerText(),'fmt.Println("<safe>")\n')
    const code=history.locator('.chat-code-block')
    const wrap=code.getByRole('button',{name:'代码自动换行',exact:true})
    await wrap.click()
    assert.equal(await wrap.getAttribute('aria-pressed'),'true')
    assert.equal(await code.locator('pre code').evaluate(node=>getComputedStyle(node).whiteSpace),'pre-wrap')
    await page.evaluate(()=>Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text=>{window.copiedCode=text}}}))
    await code.getByRole('button',{name:'复制代码',exact:true}).click()
    assert.equal(await page.evaluate(()=>window.copiedCode),'fmt.Println("<safe>")')
    assert.equal(await history.locator('input[type=checkbox]:checked').count(),1)
    assert.equal(await history.locator('script,img,[onerror],a[href^="javascript:"]').count(),0)
    assert.equal(await history.getByRole('link',{name:'文档'}).getAttribute('rel'),'noopener noreferrer')
    const input=page.getByLabel('描述你想完成的任务')
    const inputHeight=()=>input.evaluate(el=>el.getBoundingClientRect().height)
    const emptyHeight=await inputHeight()
    assert.equal(await page.getByRole('button',{name:'发送任务'}).isDisabled(),true)
    await input.fill('   ')
    assert.equal(await page.getByRole('button',{name:'发送任务'}).isDisabled(),true)
    await input.fill('第一行')
    await input.press('Shift+Enter')
    await input.pressSequentially('第二行')
    assert.equal(await input.inputValue(),'第一行\n第二行')
    await input.dispatchEvent('keydown',{key:'Enter',code:'Enter',isComposing:true,bubbles:true})
    assert.equal(await page.locator('.assistant-message--live').count(),0,'IME confirmation must not send')
    await input.fill(Array.from({length:20},(_,i)=>'第 '+i+' 行，检查多行输入是否可见。').join('\n'))
    await page.waitForFunction(()=>{const el=document.querySelector('.composer textarea');return el.scrollHeight>el.clientHeight})
    assert.ok(await inputHeight()>emptyHeight,'multiline input grows')
    assert.ok(await input.evaluate(el=>el.scrollHeight>el.clientHeight),'long drafts scroll inside the textarea')
    await input.fill('')
    await page.waitForFunction(height=>document.querySelector('.composer textarea').getBoundingClientRect().height===height,emptyHeight)
    await input.fill('这是一段会随窗口宽度换行的输入内容。'.repeat(6))
    const wideHeight=await inputHeight()
    await page.setViewportSize({width:390,height:844})
    await page.waitForFunction(height=>document.querySelector('.composer textarea').getBoundingClientRect().height>height,wideHeight)
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    await input.fill('')
    await page.setViewportSize({width:1100,height:900})
    await input.fill('test streaming')
    await page.getByRole('button',{name:'发送任务'}).click()
    const live=page.locator('.assistant-message--live .markdown-message')
    await live.locator('h2').waitFor()
    await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value==='')
    assert.equal(await input.inputValue(),'')
    assert.equal(await inputHeight(),emptyHeight,'sent drafts restore the small input height')
    assert.equal(await page.getByRole('button',{name:'停止任务'}).isVisible(),true)
    assert.equal(await live.locator('strong').innerText(),'实时粗体')
    assert.equal(await live.locator('pre code').innerText(),'partial()\n')
    assert.equal(await page.evaluate(()=>Boolean(window.markdownUnsafe)),false)
    await page.setViewportSize({width:390,height:844})
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    assert.deepEqual(errors,[])
    console.log('PASS: history/live Markdown, headings, lists, code, tables, links, unsafe HTML/URLs, incomplete fence, adaptive composer, Shift+Enter/IME, disabled/send/stop states and mobile layout')
  } finally {await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
