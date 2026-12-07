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
  async function open(projects,threads,activeId,preferences={}){
    const page=await browser.newPage({viewport:{width:1440,height:1000}});pages.push(page)
    page.setDefaultTimeout(10000)
    page.on('pageerror',error=>errors.push(String(error)))
    const active=threads.find(item=>item.id===activeId);assert.ok(active)
    await page.addInitScript(({activeId,projectId})=>{localStorage.setItem('agent-thread',activeId);localStorage.setItem('agent-project',projectId)},{activeId,projectId:active.workspace_id})
    await page.route('**/api/**',async route=>{
      const url=new URL(route.request().url()),pathname=url.pathname
      let data={}
      if(pathname==='/api/health')data={model:{provider:'fixture',model:'sidebar-fixture',configured:true}}
      else if(pathname==='/api/runtime/sidebar')data={revision:0,sort:'updated_at',pinned_order:[],project_order:[],thread_order:[],sections:[],thread_sections:{},...preferences}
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
  const section=(page,label)=>page.locator(`.thread-list > section[aria-label="${label}"]`)
  const projectNames=locator=>locator.locator('.project-heading > button:first-child > span').allTextContents()
  const threadNames=locator=>locator.locator('.thread-row:visible').evaluateAll(nodes=>nodes.map(node=>node.getAttribute('aria-label')))
  const group=(page,id)=>page.locator(`.sidebar-project-group:has(#project-threads-${id})`)
  const more=locator=>locator.getByRole('button',{name:'展开显示',exact:true})
  try{
    const page=await open([...defaults,...extras],allThreads,'p8-t18')
    const projects=section(page,'项目'),pins=section(page,'置顶'),p8=group(page,'p8')
    assert.deepEqual(await projectNames(projects),['项目1','项目2','项目3','项目4','项目5','项目8'],'the current eighth project is appended to the five newest projects')
    assert.equal(await page.locator('.sidebar-section-label').filter({hasText:'项目'}).count(),1,'one Projects heading')
    assert.deepEqual(await threadNames(p8),['项目8聊天1','项目8聊天2','项目8聊天3','项目8聊天4','项目8聊天5','项目8聊天18'],'the old restored chat remains visible beside the first five')
    assert.deepEqual(await projectNames(pins),['置顶工程'])
    assert.equal(await pins.getByRole('button',{name:'全局置顶聊天',exact:true}).count(),1)
    assert.equal(await page.locator('.sidebar').getByRole('button',{name:'全局置顶聊天',exact:true}).count(),1,'global pin does not repeat below its project')
    assert.deepEqual(await projectNames(section(page,'团队')),['自定义工程','离线工程'],'existing custom project sections remain available')
    // Projects' Show more is distinct from nested per-project pagination.
    await projects.locator(':scope > .show-project-threads').click()
    assert.deepEqual(await projectNames(projects),defaults.map(item=>item.name),'Projects expands once to every project in update order')
    assert.equal(await projects.locator(':scope > .show-project-threads').count(),0)
    await more(p8).click()
    assert.equal((await threadNames(p8)).length,16,'first thread expansion exposes fifteen plus the forced current chat')
    assert.equal(await p8.getByRole('button',{name:'项目8聊天16',exact:true}).count(),0)
    assert.equal(await p8.getByRole('button',{name:'项目8聊天18',exact:true}).count(),1)
    await more(p8).click()
    assert.deepEqual(await threadNames(p8),Array.from({length:18},(_,index)=>'项目8聊天'+(index+1)),'second increment reveals the remaining history')
    assert.equal(await more(p8).count(),0)
    assert.equal(await page.locator('.sidebar').getByRole('button',{name:/收起显示|^收起$/}).count(),0,'these lists do not gain a Show less action')
    await p8.getByText('已归档聊天 · 1',{exact:true}).click()
    await p8.getByRole('button',{name:'归档历史仍可访问',exact:true}).hover()
    assert.equal(await p8.getByRole('button',{name:'恢复聊天 归档历史仍可访问',exact:true}).isEnabled(),true)
    // Search finds a chat without expanding the collapsed project or
    // changing the restored transcript or losing expanded-list history.
    await p8.locator('.project-heading > button:first-child').click()
    assert.equal(await p8.getByRole('button',{name:'项目8聊天17',exact:true}).isVisible(),false)
    await page.locator('.sidebar').getByRole('button',{name:'搜索',exact:true}).click()
    await page.getByRole('combobox',{name:'搜索聊天或运行命令',exact:true}).fill('项目8聊天17')
    await page.getByRole('listbox',{name:'搜索结果'}).getByRole('option').filter({hasText:'项目8聊天17'}).waitFor()
    assert.equal(await p8.getByRole('button',{name:'项目8聊天17',exact:true}).isVisible(),false)
    assert.equal(await page.getByText('历史保留：项目8聊天18',{exact:true}).isVisible(),true)
    await page.keyboard.press('Escape')
    await p8.locator('.project-heading > button:first-child').click()
    assert.equal(await p8.getByRole('button',{name:'项目8聊天17',exact:true}).isVisible(),true)
    assert.equal((await threadNames(p8)).filter(name=>name.startsWith('项目8聊天')).length,18)

    // Seven project groups + a forced seventh leave one ordinary row hidden;
    // original APo reveals that last singleton instead of a redundant button.
    const seven=defaults.slice(0,7),sevenThreads=allThreads.filter(item=>item.workspace_id!=='p8')
    const singleton=await open([...seven,...extras],sevenThreads,'p7-t7')
    assert.deepEqual(await projectNames(section(singleton,'项目')),seven.map(item=>item.name))
    assert.equal(await section(singleton,'项目').locator(':scope > .show-project-threads').count(),0)
    assert.deepEqual(await threadNames(group(singleton,'p7')),Array.from({length:7},(_,index)=>'项目7聊天'+(index+1)))
    assert.equal(await more(group(singleton,'p7')).count(),0)
    assert.equal(await singleton.getByText('历史保留：项目7聊天7',{exact:true}).isVisible(),true)

    // Recents hold missing/closed/unavailable project chats, with an active
    // oldest row forced visible even when beyond the initial ten.
    const recentPage=await open([...defaults,...extras],allThreads,'unavailable-chat')
    const recents=section(recentPage,'最近')
    assert.deepEqual(await threadNames(recents),[...Array.from({length:10},(_,index)=>'最近聊天'+(index+1)),'不可用项目中的聊天'])
    assert.equal(await group(recentPage,'unavailable').getByRole('button',{name:'不可用项目中的聊天',exact:true}).count(),0)
    await more(recents).click()
    assert.equal((await threadNames(recents)).length,14)
    assert.equal(await recents.getByRole('button',{name:'已关闭项目中的聊天',exact:true}).isVisible(),true)
    assert.equal(await recents.getByRole('button',{name:'不可用项目中的聊天',exact:true}).isVisible(),true)
    await recents.getByRole('button',{name:'已关闭项目中的聊天',exact:true}).click()
    await recentPage.getByText('历史保留：已关闭项目中的聊天',{exact:true}).waitFor()
    assert.equal(await recents.getByRole('button',{name:'已关闭项目中的聊天',exact:true}).getAttribute('class').then(value=>value.includes('thread-row--active')),true)
    // Twelve recents: ten + forced twelfth leaves exactly one, revealing all.
    const recentSingleton=await open([...defaults,...extras],[...ordinary,...recent], 'recent-12')
    assert.equal((await threadNames(section(recentSingleton,'最近'))).length,12)
    assert.equal(await more(section(recentSingleton,'最近')).count(),0)
    assert.equal(await recentSingleton.getByText('历史保留：最近聊天12',{exact:true}).isVisible(),true)
    // Status and selection do not outrank actual update timestamps.
    const sortedThreads=[
      thread('sort-new','最近更新聊天','p1',28),
      thread('sort-running','较旧运行聊天','p1',20,{active_run:{id:'background-run',status:'running'}}),
      thread('sort-waiting','较旧等待聊天','p1',10,{active_run:{id:'background-wait',status:'waiting'}}),
      thread('sort-old','最早聊天','p1',1),
      thread('recent-new','最近列表新聊天','missing',28),
      thread('recent-running','最近列表运行聊天','missing',1,{active_run:{id:'recent-run',status:'running'}}),
      thread('idle-pin','空闲置顶聊天','p2',28,{pinned:true}),
      thread('run-pin','运行置顶聊天','p2',1,{pinned:true,active_run:{id:'pin-run',status:'running'}}),
      thread('idle-section','空闲分区聊天','p2',28),
      thread('run-section','运行分区聊天','p2',1,{active_run:{id:'section-run',status:'running'}})
    ]
    const preferences={thread_sections:{'idle-section':'任务','run-section':'任务'}}
    const sortedPage=await open(defaults,[...sortedThreads].reverse(),'sort-old',preferences)
    const sortedGroup=group(sortedPage,'p1')
    const expected=['最近更新聊天','较旧运行聊天','较旧等待聊天','最早聊天']
    assert.deepEqual(await threadNames(sortedGroup),expected,'descending update time regardless of API order, run state or selection')
    assert.equal(await sortedGroup.getByText('运行中',{exact:true}).count(),1)
    assert.equal(await sortedGroup.getByText('等待输入',{exact:true}).count(),1)
    assert.deepEqual(await threadNames(section(sortedPage,'最近')),['最近列表新聊天','最近列表运行聊天'])
    assert.deepEqual(await threadNames(section(sortedPage,'置顶')),['空闲置顶聊天','运行置顶聊天'])
    assert.deepEqual(await threadNames(section(sortedPage,'任务')),['空闲分区聊天','运行分区聊天'])
    for(const title of ['最近更新聊天','最早聊天']){
      await sortedGroup.getByRole('button',{name:title,exact:true}).click()
      await sortedPage.getByText('历史保留：'+title,{exact:true}).waitFor()
      assert.deepEqual(await threadNames(sortedGroup),expected,'opening another chat preserves its chronological position')
    }
    // An idle chat moves to the front only when its timestamp actually changes.
    sortedThreads.find(item=>item.id==='sort-old').updated_at='2026-10-29T00:00:00Z'
    await sortedPage.waitForFunction(()=>document.querySelector('#project-threads-p1 .thread-row')?.getAttribute('aria-label')==='最早聊天')
    assert.deepEqual(await threadNames(sortedGroup),['最早聊天','最近更新聊天','较旧运行聊天','较旧等待聊天'])
    const manualPage=await open(defaults,sortedThreads,'sort-old',{
      ...preferences,sort:'manual',thread_order:['sort-waiting','sort-new','sort-old','sort-running','idle-section','run-section'],
      pinned_order:['thread:idle-pin','thread:run-pin']
    })
    assert.deepEqual(await threadNames(group(manualPage,'p1')),['较旧等待聊天','最近更新聊天','最早聊天','较旧运行聊天'])
    assert.deepEqual(await threadNames(section(manualPage,'置顶')),['空闲置顶聊天','运行置顶聊天'])
    assert.deepEqual(await threadNames(section(manualPage,'任务')),['空闲分区聊天','运行分区聊天'])
    assert.deepEqual(errors,[])
    console.log('PASS: sidebar caps, selected chat restoration, expansion, pins, sections, search, archived/unavailable recents, descending timestamps independent of status/selection, live timestamp updates and manual order')
  }finally{await browser.close()}
})().catch(error=>{console.error(error);process.exitCode=1})
