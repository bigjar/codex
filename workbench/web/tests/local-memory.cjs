const {toggleTerminal}=require('./ui-navigation.cjs')
// Original contracts: analysis/local-memory-p23-20261015/reference/{ui,
// navigation-and-general,host-link}-contract.md. The real temporary Rust host is
// supplied by run.cjs. Only explicit transport failure/pending cases are routed.
const {chromium}=require('playwright')
const assert=require('node:assert/strict')
const http=require('node:http')
const {once}=require('node:events')
const fs=require('node:fs')
const path=require('node:path')

;(async()=>{
  if(!process.env.TEST_BASE_URL)throw Error('Use isolated tests/run.cjs local-memory')
  const base=process.env.TEST_BASE_URL
  const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
  let hold=false,held=[],modelRequests=0
  const release=()=>{hold=false;held.splice(0).forEach(send=>send())}
  const model=http.createServer((req,res)=>{
    let body='';req.on('data',chunk=>body+=chunk);req.on('end',()=>{
      modelRequests++
      const request=JSON.parse(body),lastUser=(request.messages||[]).filter(message=>message.role==='user').at(-1)
      const latestText=typeof lastUser?.content==='string'?lastUser.content:JSON.stringify(lastUser?.content||'')
      const send=()=>{if(res.destroyed)return;res.writeHead(200,{'content-type':'application/json'});res.end(JSON.stringify({choices:[{index:0,message:{role:'assistant',content:'P3 本地假模型完成。'},finish_reason:'stop'}],usage:{prompt_tokens:10,completion_tokens:10,total_tokens:20}}))}
      if(hold&&latestText.includes('P3_HELD_'))held.push(send);else send()
    })
  })
  model.listen(0,'127.0.0.1');await once(model,'listening')
  const api=async(method,url,body)=>{const response=await fetch(base+'/api/'+url,{method,headers:{'content-type':'application/json'},...(body===undefined?{}:{body:JSON.stringify(body)})});const value=await response.json();assert.ok(response.ok,`${method} ${url}: ${response.status} ${JSON.stringify(value)}`);return value}
  const originalModel=await api('GET','model-settings')
  const initial=await api('GET','runtime/local-memory')
  const hostSettings={...initial.settings,enabled:false,use_memories:false,generate_memories:false}
  let page
  try{
    await api('PUT','runtime/local-memory',hostSettings)
    await api('PUT','model-settings',{provider:'p3-fixture',model:'p3-fixture',base_url:`http://127.0.0.1:${model.address().port}/v1`,protocol:'chat',streaming:false,context_tokens:32000,output_tokens:4000})
    const fact=await api('POST','runtime/memories',{content:'P3_KEEP_EXISTING_MANUAL_FACT',reference:'P3 isolated browser fixture'})
    page=await browser.newPage({viewport:{width:1440,height:1000}})
    page.setDefaultTimeout(20000)
    const errors=[],runPosts=[],runRequests=[],inputPosts=[],memoryWrites=[]
    page.on('pageerror',error=>errors.push(String(error)))
    page.on('response',response=>{if(response.request().resourceType()==='document'&&response.status()>=400)console.error('P3 document HTTP failure',response.status(),response.url())})
    page.on('request',request=>{
      if(request.method()!=='POST'&&request.method()!=='PUT')return
      if(request.url().endsWith('/api/runs/stream')){runPosts.push(request.postDataJSON());runRequests.push(request)}
      if(/\/api\/threads\/[^/]+\/inputs$/.test(request.url()))inputPosts.push(request.postDataJSON())
      if(request.url().endsWith('/local-memory')&&request.method()==='PUT')memoryWrites.push(request.postDataJSON())
    })
    let failGet=false,failPut=false,failReset=false,resetCalls=0,pendingChat=null
    await page.route('**/api/runtime/local-memory',async route=>{
      const method=route.request().method()
      if(method==='GET'&&failGet)return route.fulfill({status:500,json:{detail:'P3 fixture GET failure'}})
      if(method==='PUT'&&failPut)return route.fulfill({status:500,json:{detail:'P3 fixture PUT failure'}})
      return route.continue()
    })
    await page.route('**/api/runtime/local-memory/reset',async route=>{
      resetCalls++
      if(failReset)return route.fulfill({status:500,json:{detail:'P3 fixture reset failure'}})
      return route.continue()
    })
    await page.route('**/api/threads/*/local-memory',async route=>{
      if(route.request().method()==='PUT'&&pendingChat){
        const pending=pendingChat;pendingChat=null
        pending.arrived(route.request().postDataJSON())
        await pending.release
        return route.fulfill({status:500,json:{detail:'P3 fixture chat update failure'}})
      }
      return route.continue()
    })
    const checked=async control=>(await control.getAttribute('aria-checked'))==='true'
    const screenshot=async name=>{if(process.env.SCREENSHOT_DIR){fs.mkdirSync(process.env.SCREENSHOT_DIR,{recursive:true});await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,name+'.png')})}}
    const waitChecked=async(control,value)=>{
      await control.waitFor()
      await page.waitForFunction(({name,value})=>{const el=[...document.querySelectorAll('[role="switch"]')].find(el=>el.getAttribute('aria-label')===name);return !!el&&el.getAttribute('aria-checked')===String(value)}, {name:await control.getAttribute('aria-label'),value})
    }
    const composer=()=>page.getByRole('textbox',{name:'描述你想完成的任务',exact:true})
    const saveDraft=async()=>page.locator('.composer .draft-status').getByText('草稿已保存',{exact:true}).waitFor()
    const settings=async()=>{await page.getByRole('button',{name:'打开个人资料菜单',exact:true}).click();const menu=page.getByRole('menu',{name:'个人资料',exact:true});await menu.getByRole('menuitem',{name:'设置',exact:true}).click();await page.getByRole('heading',{name:'常规',exact:true,level:1}).waitFor();assert.equal(new URL(page.url()).pathname,'/settings/general-settings')}
    const section=async name=>{await page.getByRole('navigation',{name:'设置',exact:true}).getByRole('button',{name,exact:true}).click();await page.getByRole('heading',{name,exact:true,level:1}).waitFor()}
    const chat=async()=>{await page.getByRole('button',{name:'首页',exact:true}).click();await composer().waitFor()}
    const newChat=async()=>{const reveal=page.getByRole('button',{name:'显示侧边栏',exact:true});if(await reveal.isVisible())await reveal.click();await page.getByRole('button',{name:'新聊天',exact:true}).click();await composer().waitFor();await page.waitForFunction(()=>!document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.disabled)}
    const prefs=()=>page.evaluate(()=>JSON.parse(localStorage.getItem('NEXUS:general-preferences:v1')))
    const sendChoice=async value=>{
      await page.getByRole('button',{name:'发送快捷键',exact:true}).click()
      const labels={enter:'按 Enter 键',cmdIfMultiline:/Enter 用于多行提示/,cmdAlways:/总是使用.*Enter/}
      await page.getByRole('menuitem',{name:labels[value],exact:typeof labels[value]==='string'}).click()
      assert.equal((await prefs()).sendShortcut,value)
    }
    const memoryDialog=()=>page.getByRole('dialog',{name:'聊天记忆',exact:true})
    const memorySwitch=name=>memoryDialog().getByRole('switch',{name,exact:true})
    const openMemories=async(prefix='')=>{
      await composer().fill(prefix+'/')
      await composer().fill(prefix+'/memories')
      await page.locator('.composer-slash-menu').getByText('记忆',{exact:true}).click()
      await memoryDialog().waitFor()
      assert.equal(await composer().inputValue(),prefix,'slash selection removes only its replacement range')
    }
    const closeMemories=async()=>{await memoryDialog().getByRole('button',{name:'完成',exact:true}).click();await memoryDialog().waitFor({state:'hidden'})}
    let settledRunCount=0
    const settled=async()=>{
      for(let i=0;runPosts.length<=settledRunCount;i++){if(i===1000)throw Error('chat never submitted its real /runs/stream request');await new Promise(resolve=>setTimeout(resolve,20))}
      const submitted=runPosts.at(-1),accepted=await runRequests.at(-1).response();assert.ok(accepted,'run stream was cancelled before acknowledgement');assert.equal(accepted.status(),200,'the real run must be accepted before polling its thread');settledRunCount=runPosts.length
      for(let i=0;;i++){
        if(i===1500)throw Error('real foreground run never reached a terminal state')
        const runs=(await api('GET','runs?thread_id='+encodeURIComponent(submitted.thread_id))).runs
        const run=runs.find(run=>run.request.prompt===submitted.prompt)
        if(run&&!['running','waiting'].includes(run.status)){assert.equal(run.status,'completed',JSON.stringify(run));break}
        await new Promise(resolve=>setTimeout(resolve,20))
      }
      await page.getByRole('button',{name:'停止任务',exact:true}).waitFor({state:'hidden'})
      await page.getByRole('button',{name:'发送任务',exact:true}).waitFor()
    }
    const waitHeld=async()=>{for(let i=0;i<200;i++){if(held.length)return;await new Promise(resolve=>setTimeout(resolve,25))}throw Error('fake model was not held')}

    await page.goto(base,{waitUntil:'networkidle'})
    await composer().fill('/memories');assert.equal(await page.locator('.composer-slash-menu').count(),0,'memory command is gated by the real host feature');assert.equal(runPosts.length,0)
    await settings()
    const navigation=page.getByRole('navigation',{name:'设置',exact:true})
    await navigation.getByText('个人',{exact:true}).waitFor()
    assert.deepEqual(await navigation.getByRole('button').allTextContents(),['常规','外观','模型','个性化','计算机历史','外部编辑器','键盘快捷键','语音与图片','远程主机','桌面与窗口','输入预测','本地用量','更新'])
    assert.equal(await page.getByRole('dialog',{name:'设置',exact:true}).count(),0,'settings are a full page, not a modal')
    assert.equal(await page.getByText(/fixture@example|升级到|管理账户|退出登录/).count(),0,'no fabricated account or billing rows')
    const search=page.getByRole('searchbox',{name:'搜索设置',exact:true})
    await search.fill('个性化');assert.equal(await navigation.getByRole('button',{name:'常规',exact:true}).count(),0);await navigation.getByRole('button',{name:'个性化',exact:true}).waitFor()
    await search.fill('常规');assert.equal(await navigation.getByRole('button',{name:'个性化',exact:true}).count(),0)
    await search.fill('记忆');assert.equal(await navigation.getByRole('button',{name:'常规',exact:true}).count(),0);await navigation.getByRole('button',{name:'个性化',exact:true}).waitFor()
    await search.fill('终端');assert.equal(await navigation.getByRole('button',{name:'个性化',exact:true}).count(),0);await navigation.getByRole('button',{name:'常规',exact:true}).waitFor()
    await search.fill('')
    await page.getByRole('button',{name:'右侧',exact:true}).click();assert.equal((await prefs()).terminalPosition,'right')
    await page.getByRole('button',{name:'底部',exact:true}).click();assert.equal((await prefs()).terminalPosition,'bottom')
    await page.getByRole('button',{name:'右侧',exact:true}).click()
    for(const choice of ['cmdAlways','cmdIfMultiline','enter'])await sendChoice(choice)
    for(const [label,value] of [['引导','steer'],['排队','queue']]){await page.getByRole('button',{name:label,exact:true}).click();assert.equal((await prefs()).followUp,value)}
    await screenshot('memory-general-desktop')
    await page.reload({waitUntil:'networkidle'});await page.getByRole('heading',{name:'常规',exact:true,level:1}).waitFor();assert.deepEqual(await prefs(),{terminalPosition:'right',sendShortcut:'enter',followUp:'queue',autoPreview:true})

    failGet=true;await section('个性化')
    await page.getByRole('alert').filter({hasText:/无法加载.*NEXUS.*记忆设置/}).waitFor()
    assert.equal(await page.getByRole('switch',{name:/启用.*NEXUS.*记忆/}).count(),0,'a failed GET must not invent unchecked controls')
    failGet=false;await page.getByRole('button',{name:'重试',exact:true}).click()
    const master=page.getByRole('switch',{name:/^启用\s*NEXUS\s*记忆$/})
    const assisted=page.getByRole('switch',{name:'允许从使用工具的聊天中生成记忆',exact:true})
    await master.waitFor();assert.equal(await checked(master),false);assert.equal(await assisted.isDisabled(),true)
    const content=page.locator('.nexus-settings-page')
    const text=await content.innerText();assert.ok(text.indexOf('启用 NEXUS 记忆功能')<text.indexOf('允许从使用工具的聊天中生成记忆'));assert.ok(text.indexOf('允许从使用工具的聊天中生成记忆')<text.indexOf('删除 NEXUS 记忆'))
    assert.equal(await content.getByText(/Codex|ChatGPT/).count(),0,'visible memory copy uses the NEXUS brand adaptation')
    assert.equal(await content.getByRole('link',{name:'了解更多',exact:true}).getAttribute('href'),'https://developers.openai.com/codex/memories')
    await page.getByRole('button',{name:'本地主机',exact:true}).click()
    assert.equal(await page.getByRole('menuitem',{name:'本地主机',exact:true}).count(),1)
    assert.equal(await page.getByRole('menuitem').count(),1,'only the real local host is offered')
    await page.getByRole('menuitem',{name:'本地主机',exact:true}).click()
    await master.click();await waitChecked(master,true)
    let actual=await api('GET','runtime/local-memory');assert.deepEqual([actual.settings.enabled,actual.settings.use_memories,actual.settings.generate_memories],[true,true,true])
    await assisted.click();await waitChecked(assisted,true);actual=await api('GET','runtime/local-memory');assert.equal(actual.settings.disable_on_external_context,false)
    failPut=true;await master.click();await page.getByText(/无法保存.*记忆/).first().waitFor();await waitChecked(master,true);assert.equal((await api('GET','runtime/local-memory')).settings.enabled,true)
    failPut=false
    await master.click();await waitChecked(master,false);actual=await api('GET','runtime/local-memory');assert.deepEqual([actual.settings.enabled,actual.settings.use_memories,actual.settings.generate_memories],[false,false,false]);assert.equal(await assisted.isDisabled(),true)
    await master.click();await waitChecked(master,true);actual=await api('GET','runtime/local-memory');assert.deepEqual([actual.settings.enabled,actual.settings.use_memories,actual.settings.generate_memories],[true,true,true])
    await screenshot('memory-personalization-desktop')
    const deletion=page.getByRole('button',{name:'删除',exact:true})
    await deletion.click();let reset=page.getByRole('dialog',{name:/要删除全部\s*NEXUS\s*记忆吗/});await reset.waitFor();const beforeCancel=resetCalls
    assert.equal(Math.round((await reset.boundingBox()).width),420)
    await page.setViewportSize({width:390,height:844});assert.ok((await reset.boundingBox()).width<=390*.92+1);assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    await reset.getByRole('button',{name:'取消',exact:true}).click();assert.equal(resetCalls,beforeCancel)
    await page.setViewportSize({width:1440,height:1000})
    await deletion.click();reset=page.getByRole('dialog',{name:/要删除全部\s*NEXUS\s*记忆吗/});failReset=true;await reset.getByRole('button',{name:'删除',exact:true}).click();await page.getByText(/无法删除\s*NEXUS\s*记忆/).waitFor();assert.equal(await reset.isVisible(),true)
    failReset=false;await reset.getByRole('button',{name:'删除',exact:true}).click();await reset.waitFor({state:'hidden'});assert.equal(resetCalls,beforeCancel+2)
    assert.ok((await api('GET','runtime/memories')).memories.some(item=>item.id===fact.id&&item.content==='P3_KEEP_EXISTING_MANUAL_FACT'))
    actual=await api('GET','runtime/local-memory');assert.deepEqual([actual.settings.enabled,actual.settings.use_memories,actual.settings.generate_memories],[true,true,true],'reset itself does not silently disable memory')
    console.log('P3 evidence: settings navigation, general persistence, host controls/error rollback and reset with manual facts preserved')

    await chat();await newChat()
    const postsBeforeSlash=runPosts.length
    await composer().fill('保留前缀 /memories')
    const candidate=page.locator('.composer-slash-menu').getByText('记忆',{exact:true});await candidate.waitFor()
    await composer().dispatchEvent('keydown',{key:'Enter',code:'Enter',keyCode:229,isComposing:true,bubbles:true})
    assert.equal(await memoryDialog().count(),0);assert.equal(runPosts.length,postsBeforeSlash)
    await composer().dispatchEvent('keydown',{key:'Escape',code:'Escape',keyCode:229,isComposing:true,bubbles:true});assert.equal(await candidate.isVisible(),true)
    await composer().press('Escape');await candidate.waitFor({state:'hidden'});assert.equal(await composer().inputValue(),'保留前缀 /memories')
    await openMemories('保留前缀 ')
    assert.equal(Math.round((await memoryDialog().boundingBox()).width),400)
    assert.equal(runPosts.length,postsBeforeSlash,'slash selection must not send a prompt')
    assert.equal(await memoryDialog().getByText(/从 ChatGPT 导入/).count(),0)
    await memorySwitch('使用记忆').click();await waitChecked(memorySwitch('使用记忆'),false);assert.equal(await checked(memorySwitch('生成记忆')),true,'use and generate are independent')
    await memorySwitch('生成记忆').click();await waitChecked(memorySwitch('生成记忆'),false)
    await closeMemories();await saveDraft();await page.reload({waitUntil:'networkidle'});await openMemories('保留前缀 ');assert.equal(await checked(memorySwitch('使用记忆')),false);assert.equal(await checked(memorySwitch('生成记忆')),false)
    actual=await api('GET','runtime/local-memory');assert.deepEqual([actual.settings.use_memories,actual.settings.generate_memories],[true,true],'chat draft must not mutate host defaults')
    await closeMemories();await composer().fill('P3_FIRST_CHAT_BINDING');await page.getByRole('button',{name:'发送任务',exact:true}).click();await settled()
    const first=await page.evaluate(()=>localStorage.getItem('agent-thread'))
    actual=await api('GET',`threads/${first}/local-memory`);assert.deepEqual([actual.chat.use_memories,actual.chat.generate_memories,actual.chat.locked],[false,false,true])
    await openMemories();assert.equal(await memorySwitch('使用记忆').isDisabled(),true);await memoryDialog().getByText('对话开始后无法更改',{exact:true}).waitFor()
    const generationSaved=page.waitForResponse(response=>response.url().endsWith(`/api/threads/${first}/local-memory`)&&response.request().method()==='PUT');await memorySwitch('生成记忆').click();assert.equal((await generationSaved).status(),200);await waitChecked(memorySwitch('生成记忆'),true);assert.equal((await api('GET',`threads/${first}/local-memory`)).chat.generate_memories,true)
    let arrived,unblock;const received=new Promise(resolve=>arrived=resolve),blocked=new Promise(resolve=>unblock=resolve);pendingChat={arrived,release:blocked}
    await memorySwitch('生成记忆').click();assert.equal((await received).generate_memories,false);assert.equal(await checked(memorySwitch('生成记忆')),false);assert.equal(await memorySwitch('生成记忆').isDisabled(),true)
    unblock();await waitChecked(memorySwitch('生成记忆'),true);assert.equal((await api('GET',`threads/${first}/local-memory`)).chat.generate_memories,true)
    assert.equal(await page.getByText('P3 fixture chat update failure',{exact:true}).count(),0,'the original chat mutation rolls back without a new error toast')
    let lateArrived,lateUnblock;const lateReceived=new Promise(resolve=>lateArrived=resolve),lateBlocked=new Promise(resolve=>lateUnblock=resolve);pendingChat={arrived:lateArrived,release:lateBlocked}
    await memorySwitch('生成记忆').click();await lateReceived;await closeMemories();await newChat();await openMemories();assert.equal(await checked(memorySwitch('使用记忆')),true);assert.equal(await checked(memorySwitch('生成记忆')),true)
    const lateResponse=page.waitForResponse(response=>response.url().endsWith(`/api/threads/${first}/local-memory`)&&response.request().method()==='PUT');lateUnblock();await lateResponse
    assert.equal(await checked(memorySwitch('生成记忆')),true,'a late failure from the previous chat must not roll back this draft');assert.equal((await api('GET',`threads/${first}/local-memory`)).chat.generate_memories,true);await closeMemories()
    await composer().fill('P3_SECOND_CHAT');await page.getByRole('button',{name:'发送任务',exact:true}).click();await settled();const second=await page.evaluate(()=>localStorage.getItem('agent-thread'));assert.notEqual(second,first)
    await page.getByRole('button',{name:'P3_FIRST_CHAT_BINDING',exact:true}).click();await openMemories();assert.equal(await checked(memorySwitch('使用记忆')),false)
    await closeMemories();await page.getByRole('button',{name:'P3_SECOND_CHAT',exact:true}).click();await openMemories();assert.equal(await checked(memorySwitch('使用记忆')),true)
    await page.setViewportSize({width:390,height:844});const bounds=await memoryDialog().boundingBox();assert.ok(bounds.width<=390*.92+1);assert.ok(bounds.x>=0&&bounds.x+bounds.width<=391);assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false)
    if(process.env.SCREENSHOT_DIR){fs.mkdirSync(process.env.SCREENSHOT_DIR,{recursive:true});await page.screenshot({path:path.join(process.env.SCREENSHOT_DIR,'memory-chat-narrow.png')})}
    await closeMemories();await page.setViewportSize({width:1440,height:1000})
    console.log('P3 evidence: inline slash/IME/range, durable independent preferences, real first binding, existing-chat rollback and scope, narrow dialog')

    // General controls drive actual shell creation and keyboard behavior.
    await settings();await sendChoice('cmdAlways');await chat();await newChat();await composer().fill('P3_CMD_ALWAYS');const beforeKeyboard=runPosts.length;await composer().press('Enter');assert.equal(runPosts.length,beforeKeyboard);assert.match(await composer().inputValue(),/\n/);await composer().press('ControlOrMeta+Enter');await settled();assert.equal(runPosts.length,beforeKeyboard+1)
    await settings();await sendChoice('cmdIfMultiline');await chat();await newChat();await composer().fill('P3_SINGLE_LINE');await composer().press('Enter');await settled();await newChat();await composer().fill('P3_MULTILINE\nSECOND_LINE');const beforeMultiline=runPosts.length;await composer().press('Enter');assert.equal(runPosts.length,beforeMultiline);await composer().press('ControlOrMeta+Enter');await settled();assert.equal(runPosts.length,beforeMultiline+1)
    await settings();await sendChoice('enter');await chat();await newChat();await toggleTerminal(page);await page.locator('.shell-pane--content .terminal-panel-body, .shell-pane--content .xterm').first().waitFor();assert.equal(await page.locator('.shell-pane--bottom').count(),0,'new terminal honors right preference');await page.getByRole('button',{name:/^结束终端 Shell/}).click()
    await settings();await page.getByRole('button',{name:'底部',exact:true}).click();await chat();await toggleTerminal(page);await page.getByRole('region',{name:'交互终端',exact:true}).waitFor();await page.getByRole('button',{name:/^结束终端 Shell/}).click()
    for(const [label,mode,inverse] of [['排队','queue',false],['引导','steer',false],['排队','steer',true]]){
      await settings();await page.getByRole('button',{name:label,exact:true}).click();await chat();await newChat();hold=true;const tag='P3_HELD_'+mode+'_'+inverse;await composer().fill(tag)
      const acknowledged=page.waitForResponse(response=>response.url().endsWith('/api/runs/stream')&&response.request().method()==='POST'&&response.request().postDataJSON().prompt===tag)
      await page.getByRole('button',{name:'发送任务',exact:true}).click();assert.equal((await acknowledged).status(),200);await waitHeld();await page.getByRole('button',{name:'停止任务',exact:true}).waitFor();await composer().fill('P3_FOLLOW_'+mode+'_'+inverse)
      await page.waitForFunction(()=>document.querySelector('button[aria-label="加入消息队列"]')?.disabled===false)
      console.log('P3 follow-up evidence pending',label,mode,inverse)
      const nextInput=page.waitForRequest(request=>/\/api\/threads\/[^/]+\/inputs$/.test(request.url())&&request.method()==='POST');await composer().press(inverse?'ControlOrMeta+Enter':'Enter');const request=await nextInput;assert.equal(request.postDataJSON().mode,mode);release();await settled()
      const thread=runPosts.at(-1).thread_id
      for(let i=0;;i++){const inputs=await api('GET',`threads/${thread}/inputs`),runs=(await api('GET','runs?thread_id='+encodeURIComponent(thread))).runs;if(!inputs.messages.some(input=>['pending','sending','delivering'].includes(input.status))&&!runs.some(run=>['running','waiting'].includes(run.status)))break;if(i===500)throw Error('follow-up did not finish its real queue/steer lifecycle');await new Promise(resolve=>setTimeout(resolve,25))}
    }
    assert.ok(memoryWrites.some(write=>write.enabled===true&&write.use_memories===true&&write.generate_memories===true))
    assert.ok(inputPosts.some(input=>input.mode==='queue')&&inputPosts.some(input=>input.mode==='steer'))
    assert.ok(modelRequests>0);assert.deepEqual(errors,[])
    console.log('PASS: original settings navigation/general preferences, real host memory controls/errors/reset, inline slash/IME/range, independent durable chat preferences/binding/rollback/scope, narrow dialogs, real terminal/send/follow-up behavior')
  }finally{
    release()
    if(page)await page.close()
    await browser.close()
    await api('PUT','runtime/local-memory',{...initial.settings,enabled:false,generate_memories:false}).catch(()=>{})
    await api('PUT','model-settings',originalModel).catch(()=>{})
    model.close()
  }
})().catch(error=>{console.error(error);process.exitCode=1})
