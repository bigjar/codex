const draftFixture=require('./draft-fixture.cjs')()
const { chromium } = require('playwright')
const assert = require('node:assert/strict')
const content = [
 '## Mermaid 验证', '```mermaid', 'flowchart LR', ' subgraph app[应用]', ' A["开始<br/>第二行 &amp; 更多"] -->|"接口<br/>请求"| B[结束]', ' end', '```',
 '```mermaid', 'sequenceDiagram', ' Alice->>Bob: Hello', '```',
 '```mermaid', 'flowchart LR', ' A[unfinished', '```',
 '```mermaid', 'flowchart LR', ' X[Safe] --> Y[End]', ' click X "javascript:alert(1)"', '```',
 '```mermaid', 'flowchart LR', ' Math["$$\\frac{1}{2}+x^2$$"] --> Result["数学标签"]', '```',
 '```go', 'fmt.Println("unchanged")', '```',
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
          const send=text=>controller.enqueue(new TextEncoder().encode(JSON.stringify({kind:'model_delta',text})+'\n'))
          send('```mermaid\nflowchart LR\n A[unfinished')
          window.setTimeout(()=>send('] --> B[完成]\n```'),1800)

        }}),{headers:{'Content-Type':'application/x-ndjson'}}))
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
    const images=history.locator('.mermaid-preview img')
    await images.nth(3).waitFor()
    assert.equal(await history.locator('.mermaid-diagram').count(),5)
    assert.equal(await images.count(),4)
    for (const img of await images.all()) {
      await img.evaluate(el=>el.decode())
      assert.ok(await img.evaluate(el=>el.naturalWidth>0 && el.naturalHeight>0))
      const svg=decodeURIComponent((await img.getAttribute('src')).split(',').slice(1).join(','))
      assert.match(svg,/<svg/)
      assert.equal(await page.evaluate(xml=>new DOMParser().parseFromString(xml,'image/svg+xml').querySelector('parsererror')?.textContent ?? null,svg),null)
      assert.doesNotMatch(svg,/<script|javascript:/i)
    }
    const mathSvg=decodeURIComponent((await history.locator('.mermaid-diagram').nth(4).locator('img').getAttribute('src')).split(',').slice(1).join(','))
    assert.match(mathSvg,/<math(?:\s|>)/)
    assert.match(mathSvg,/<mfrac(?:\s|>)/)
    assert.match(mathSvg,/<msup(?:\s|>)/)
    assert.match(await history.locator('.mermaid-diagram').nth(2).innerText(),/暂无法渲染/)
    await history.locator('.mermaid-diagram details > summary').first().click()
    assert.match(await history.locator('.mermaid-diagram details pre').first().innerText(),/第二行/)
    assert.equal(await history.locator('pre > code.language-go').innerText(),'fmt.Println("unchanged")\n')
    await page.getByLabel('描述你想完成的任务').fill('test streaming')
    await page.getByRole('button',{name:'发送任务'}).click()
    const live=page.locator('.assistant-message--live .markdown-message')
    await live.getByText('图表暂无法渲染，显示源码（可能尚未输出完整或语法有误）。',{exact:true}).waitFor()
    await live.locator('.mermaid-preview img').waitFor()
    await live.locator('.mermaid-preview img').evaluate(el=>el.decode())
    await page.setViewportSize({width:390,height:844})
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    assert.deepEqual(errors,[])
    const originalImage=await live.locator('.mermaid-preview img').elementHandle()
    await page.waitForTimeout(1200)
    assert.equal(await originalImage.evaluate(el=>el.isConnected),true,'timer does not remount diagram')
    await live.locator('.mermaid-preview img').scrollIntoViewIfNeeded()
    await page.screenshot({path:'/tmp/codex-workbench-mermaid-mobile.png'})
    await images.first().dispatchEvent('error')
    assert.match(await history.locator('.mermaid-diagram').first().innerText(),/暂无法渲染/)
    console.log('PASS: flowchart, sequence, KaTeX fraction/exponent MathML, decoded SVG images, invalid fallback, source, safe links, streaming repair and mobile')
  } finally {await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
