// Full API fixtures: exercise the visible sidebar without user data/model calls.
const {chromium}=require('playwright')
const assert=require('node:assert/strict')

;(async()=>{
  if(!process.env.TEST_BASE_URL)throw Error('Use tests/run.cjs sidebar-layout')
  const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
  const errors=[]
  const project=(id,name,extra={})=>({id,name,path:'/tmp/sidebar-fixture/'+id,available:true,closed:false,...extra})
  const defaults=Array.from({length:8},(_,index)=>project('p'+(index+1),'项目'+(index+1)))
  const extras=[project('pinned','置顶工程',{pinned:true}),project('custom','自定义工程',{section:'团队'}),project('unavailable','离线工程',{available:false,section:'团队'}),project('closed','已关闭工程',{closed:true})]
  const thread=(id,title,workspace,day,extra={})=>({id,title,workspace_id:workspace,created_at:'2026-09-01T00:00:00Z',updated_at:`2026-10-${String(day).padStart(2,'0')}T00:00:00Z`,...extra})
  const ordinary=defaults.flatMap((p,index)=>Array.from({length:index===7?18:index===6?7:1},(_,item)=>thread(`${p.id}-t${item+1}`,`${p.name}聊天${item+1}`,p.id,25-index)))
  // Give each project's oldest active thread an older timestamp to prove forced
  // visibility, independent of API array order and the first-page sort order.
  for(const item of ordinary)if(item.workspace_id==='p8'||item.workspace_id==='p7')item.updated_at=new Date(Date.parse(item.updated_at)-Number(item.id.split('-t')[1])*60000).toISOString()
  const pinned=thread('pin-chat','全局置顶聊天','p2',10,{pinned:true})
  const recent=Array.from({length:12},(_,index)=>thread('recent-'+(index+1),'最近聊天'+(index+1),'missing-'+index,16-index))
  const closed=thread('closed-chat','已关闭项目中的聊天','closed',3)
  const unavailable=thread('unavailable-chat','不可用项目中的聊天','unavailable',2)
  const archived=thread('archived-chat','归档历史仍可访问','p8',1,{archived:true})
  const allThreads=[...ordinary,pinned,thread('pinned-project-chat','置顶工程聊天','pinned',15),thread('custom-chat','自定义分区聊天','custom',14),...recent,closed,unavailable,archived]
  const pages=[]
  let draftSaveGate=null,failDraftSave=false
  async function open(projects,threads,activeId){
    const draftFixture=require('./draft-fixture.cjs')();const page=await browser.newPage({viewport:{width:1440,height:1000}});pages.push(page)
    page.setDefaultTimeout(10000)
    page.on('pageerror',error=>errors.push(String(error)))
    const active=threads.find(item=>item.id===activeId);assert.ok(active)
    await page.addInitScript(({activeId,projectId})=>{localStorage.setItem('agent-thread',activeId);localStorage.setItem('agent-project',projectId)},{activeId,projectId:active.workspace_id})
    await page.route('**/api/**',async route=>{
      if(/\/dev\/drafts\/composer$/.test(new URL(route.request().url()).pathname)&&route.request().method()==='PUT'){
        if(draftSaveGate)await draftSaveGate
        if(failDraftSave){await route.fulfill({status:400,json:{detail:'草稿版本冲突'}});return}
      }
      if(await draftFixture(route))return;const url=new URL(route.request().url()),pathname=url.pathname
      let data={}
      if(pathname==='/api/health')data={model:{provider:'fixture',model:'sidebar-fixture',configured:true}}
      else if(pathname==='/api/runtime/sidebar')data={revision:0,sort:'updated_at',pinned_order:[],project_order:[],thread_order:[],sections:[],thread_sections:{}}
      else if(pathname==='/api/threads/search')data={matches:[],truncated:false}
      else if(pathname==='/api/runtime/projects')data={projects}
      else if(pathname==='/api/threads')data={threads}
      else if(/^\/api\/threads\/[^/]+$/.test(pathname)){
        const id=decodeURIComponent(pathname.split('/').pop()),item=threads.find(value=>value.id===id)
        if(!item)throw Error('Unexpected thread detail '+id)
        data={thread:item,messages:[{id:'history-'+id,role:'assistant',content:'历史保留：'+item.title}],memory:{summary_count:0},run_options:{workspace_id:item.workspace_id,isolation:'shared',review:false,acceptance:[]}}
      }else if(pathname==='/api/runtime/options')data={workspaces:projects.filter(item=>!item.closed).map(item=>({id:item.id,path:item.path})),profiles:{},models:{roles:{}}}
      else if(pathname==='/api/runtime/memories')data={memories:[]}
      else if(pathname==='/api/runs')data={runs:[]}
      else if(pathname==='/api/scheduled-tasks')data={tasks:[]}
      else if(pathname==='/api/integrations/plugins')data={installed:[],catalog:[],errors:[]}
      else if(pathname==='/api/integrations/skills')data={skills:[],errors:[]}
      else if(pathname==='/api/integrations/connectors')data={connectors:[]}
      await route.fulfill({status:200,json:data})
    })
    await page.goto(process.env.TEST_BASE_URL,{waitUntil:'networkidle'})
    await page.getByText('历史保留：'+active.title,{exact:true}).waitFor()
    await page.locator('.sidebar').waitFor()
    return page
  }

  try{
    const page=await open([...defaults,...extras],allThreads,'p8-t18')
    const shot=async name=>{if(process.env.SPACING_SCREENSHOTS){const fs=require('fs');fs.mkdirSync(process.env.SPACING_SCREENSHOTS,{recursive:true});await page.screenshot({path:process.env.SPACING_SCREENSHOTS+'/'+name+'.png',animations:'disabled'})}}
    const p8=page.locator('.sidebar-project-group:has(#project-threads-p8)');await p8.scrollIntoViewIfNeeded()
    const metrics=await p8.evaluate(n=>{const rows=[...n.querySelectorAll('.project-thread-list>.thread-item')],r=rows[0].querySelector('.thread-row'),p=n.querySelector('.project-heading button:first-child'),s=getComputedStyle(r);return{rows:rows.map(n=>n.getBoundingClientRect().height),pitch:rows[1].getBoundingClientRect().y-rows[0].getBoundingClientRect().y,inset:parseFloat(s.paddingLeft),font:s.fontSize,weight:s.fontWeight,line:s.lineHeight,projectHeight:p.getBoundingClientRect().height,projectText:p.querySelector('span').getBoundingClientRect().x-p.getBoundingClientRect().x}})
    assert.ok(metrics.rows.every(h=>h===30),JSON.stringify(metrics));assert.equal(metrics.pitch,31);assert.equal(metrics.inset,32);assert.equal(metrics.font,'14px');assert.equal(metrics.weight,'430');assert.equal(metrics.line,'21px');assert.equal(metrics.projectHeight,30);assert.equal(metrics.projectText,32)
    await p8.locator('.project-heading').hover();await page.waitForFunction(()=>Number(getComputedStyle(document.querySelector('#project-threads-p8').previousElementSibling.querySelector('button>svg:nth-child(2)')).opacity)===0)
    assert.equal(await p8.locator('.show-project-threads').evaluate(n=>getComputedStyle(n).textAlign),'left');await p8.getByText('已归档聊天 · 1',{exact:true}).click();const aligned=await p8.evaluate(n=>{const group=n.getBoundingClientRect(),normal=n.querySelector('.thread-row').getBoundingClientRect(),archive=n.querySelector('.archived-thread-list .thread-row').getBoundingClientRect(),summary=n.querySelector('.archived-thread-list summary');return{normal:normal.x-group.x+parseFloat(getComputedStyle(n.querySelector('.thread-row')).paddingLeft),archive:archive.x-group.x+parseFloat(getComputedStyle(n.querySelector('.archived-thread-list .thread-row')).paddingLeft),summary:summary.getBoundingClientRect().x-group.x+parseFloat(getComputedStyle(summary).paddingLeft)}});assert.equal(aligned.archive,aligned.normal);assert.equal(aligned.summary,aligned.normal)
    await p8.locator('.project-heading>button:first-child').click();assert.equal(await p8.locator('.thread-row').first().isVisible(),false);await p8.locator('.project-heading>button:first-child').click();assert.equal(await p8.locator('.thread-row').first().isVisible(),true)
    const input=page.getByLabel('描述你想完成的任务');await input.fill('');await page.waitForFunction(()=>document.querySelector('.composer .draft-status')?.textContent==='草稿已保存')
    const empty=await page.evaluate(()=>{const c=document.querySelector('.composer'),t=c.querySelector('textarea'),s=getComputedStyle(t);return{height:c.getBoundingClientRect().height,editor:t.getBoundingClientRect().height,line:s.lineHeight,radius:getComputedStyle(c).borderRadius,context:c.querySelector('.composer-context').getClientRects().length,control:c.querySelector('.submit-button').getBoundingClientRect().height}})
    assert.deepEqual(empty,{height:98,editor:44,line:'20px',radius:'22px',context:0,control:28});assert.equal(await page.getByRole('button',{name:'当前项目',exact:true}).count(),1);assert.deepEqual(await page.locator('.composer .model-button,.composer .permission-trigger').evaluateAll(nodes=>nodes.map(n=>n.getBoundingClientRect().height)),[28,28]);await shot('desktop-spacing')
    const geometry=()=>page.locator('.composer').evaluate(n=>{const c=n.getBoundingClientRect(),t=n.querySelector('.composer-toolbar').getBoundingClientRect();return{top:c.top,bottom:c.bottom,height:c.height,toolbarTop:t.top}})
    const stable=await geometry()
    for(const text of ['腾讯文档','腾讯文档skill','腾讯文档skill不需要认证登录吗']){
      let release;draftSaveGate=new Promise(resolve=>{release=resolve})
      try{
        const saving=page.waitForRequest(request=>/\/dev\/drafts\/composer$/.test(new URL(request.url()).pathname)&&request.method()==='PUT')
        await input.fill(text)
        await page.waitForFunction(()=>document.querySelector('.composer .draft-status')?.textContent==='正在保存草稿…')
        assert.deepEqual(await geometry(),stable,'typing/pending autosave must not move the composer or toolbar')
        await saving
        assert.deepEqual(await geometry(),stable,'in-flight autosave must not move the composer or toolbar')
      }finally{draftSaveGate=null;release()}
      await page.waitForFunction(()=>document.querySelector('.composer .draft-status')?.textContent==='草稿已保存')
      assert.deepEqual(await geometry(),stable,'completed autosave must not move the composer or toolbar')
    }
    failDraftSave=true;await input.fill('保存冲突时保留草稿')
    await page.waitForFunction(()=>document.querySelector('.composer .draft-status')?.textContent.includes('草稿未落盘'))
    const failure=page.locator('.composer .draft-status');assert.ok((await failure.innerText()).includes('草稿版本冲突'));assert.equal(await failure.evaluate(n=>getComputedStyle(n).position),'static');assert.equal(await input.inputValue(),'保存冲突时保留草稿');await page.getByRole('button',{name:'重新读取已保存草稿'}).waitFor()
    failDraftSave=false;await input.fill('');await page.waitForFunction(()=>document.querySelector('.composer .draft-status')?.textContent==='草稿已保存')
    const draft=('iiiiiiiiii ').repeat(50);await input.fill(draft);await input.evaluate(n=>n.setSelectionRange(9,31));const before=await input.evaluate(n=>({height:n.clientHeight,width:n.clientWidth,value:n.value}))
    // Use the actual preference event: the product owns its inherited font token.
    await page.evaluate(()=>{const x={theme:'dark',uiFont:'Menlo',displayName:'Spacing fixture',codeFont:'ui-monospace',accent:'#339cff',background:'',foreground:'',companion:'off'};localStorage.setItem('nexus:appearance:v1',JSON.stringify(x));window.dispatchEvent(new Event('nexus:appearance-changed'))})
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('.composer textarea')).fontFamily.includes('Menlo'))
    await page.waitForFunction(old=>{const t=document.querySelector('.composer textarea');return t.clientHeight!==old&&t.clientHeight>=Math.min(t.scrollHeight,innerHeight*.25)-1},before.height)
    const after=await input.evaluate(n=>({height:n.clientHeight,width:n.clientWidth,value:n.value,start:n.selectionStart,end:n.selectionEnd}));assert.notEqual(after.height,before.height,'font changes must reflow at a fixed width');assert.equal(after.width,before.width);assert.equal(after.value,draft);assert.equal(after.start,9);assert.equal(after.end,31);assert.ok(after.height<=250);await shot('font-reflow')
    await input.fill('line one\nline two\nline three\nline four');assert.equal(await input.evaluate(n=>n.clientHeight),80);await input.fill('');assert.equal(await input.evaluate(n=>n.clientHeight),44)
    await input.fill(('long draft WWWW 中文 ').repeat(400));assert.ok(await input.evaluate(n=>n.clientHeight<=innerHeight*.25&&n.scrollHeight>n.clientHeight));await input.fill('')
    for(const width of [760,430,320]){await page.setViewportSize({width,height:900});if(await page.locator('.workspace-sidebar-toggle').getAttribute('aria-expanded')==='true')await page.locator('.workspace-sidebar-toggle').click();await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));const geometry=await page.evaluate(()=>{const c=document.querySelector('.composer').getBoundingClientRect(),buttons=[...document.querySelectorAll('.composer .composer-toolbar button,.composer .voice-session-trigger')].filter(n=>n.getClientRects().length).map(n=>n.getBoundingClientRect());return{overflow:document.documentElement.scrollWidth>innerWidth,outside:buttons.some(r=>r.left<c.left||r.right>c.right),overlap:buttons.some((a,i)=>buttons.some((b,j)=>i<j&&a.left<b.right&&b.left<a.right&&Math.abs(a.y-b.y)<10))}});assert.deepEqual(geometry,{overflow:false,outside:false,overlap:false},JSON.stringify({width,geometry}));await shot('narrow-'+width)}
    assert.deepEqual(errors,[]);console.log('PASS: 30px sidebar rows/31px pitch/32px labels, archive alignment and collapse, 430 weight, 98px desktop composer/44px editor/20px line/28px send, stable typing/autosave geometry with visible save conflicts, live font reflow with draft/selection, grow/shrink and 760/430/320px controls; isolated synthetic API')
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1})
