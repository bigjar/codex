const {reviewFile,reviewSource,reviewFileAction,reviewBranch,reviewCommit,reviewOptions}=require('../../web/tests/ui-navigation.cjs')
const {toggleTerminal}=require('../../web/tests/ui-navigation.cjs')
const {workspaceAction,chatView,useNativeTools}=require('../../web/tests/ui-navigation.cjs')
const {openContent,waitProject}=require('../../web/tests/ui-navigation.cjs')
const {_electron:electron}=require('playwright')
const assert=require('node:assert/strict')
const fs=require('node:fs/promises')
const path=require('node:path')
const os=require('node:os')
const http=require('node:http')
const {once}=require('node:events')
const {execFileSync}=require('node:child_process')

;(async()=>{
  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-electron-'))
  const workspace=path.join(temp,'workspace');await fs.mkdir(workspace)
  let rejectFixture;const fixtureFailure=new Promise((_,reject)=>{rejectFixture=reject});void fixtureFailure.catch(()=>{})
  const submitted=[],uploaded=[]
  let nativeNodeCalls=0,nativeNodePid
  const fixture=http.createServer((request,response)=>{
    const url=new URL(request.url,'http://localhost')
    if(url.pathname==='/upload-file'){const chunks=[];request.on('data',c=>chunks.push(c));request.on('end',()=>{uploaded.push(Buffer.concat(chunks).toString());response.end('saved')});return}
    if(url.pathname==='/v1/chat/completions') {
      let body='';request.on('data',chunk=>body+=chunk);request.on('end',()=>{
        try {
        const input=JSON.parse(body)
        const instruction=input.messages?.[0]
        if(instruction?.role==='system'&&typeof instruction.content==='string'&&instruction.content.startsWith('根据当前对话预测用户最可能接着发送')){
          assert.equal(input.stream,false)
          response.setHeader('content-type','application/json')
          response.end(JSON.stringify({choices:[{message:{role:'assistant',content:'再核对一下这轮验证结果。'},finish_reason:'stop'}]}))
          return
        }
        assert.equal(input.stream,true)
        const nodeTask=process.platform==='darwin'&&input.messages.some(message=>message.role==='user'&&JSON.stringify(message.content).includes('验证桌面客户端流式任务'))
        if(nodeTask){
          assert.ok(input.tools.some(tool=>tool.function?.name==='wb_node_repl'),'installed kernel advertises real sandboxed node_repl')
          const evidence=input.messages.filter(message=>message.role==='tool').map(message=>JSON.stringify(message.content)).join('\n')
          const matched=evidence.match(/DESKTOP_NODE_PID=(\d+)/);if(matched)nativeNodePid=Number(matched[1])
          let cell
          if(!evidence.includes('DESKTOP_NODE_FIRST_RESULT'))cell={id:'desktop-node-first',code:"var desktopNative={count:40};function desktopPlusTwo(n){return n+2};text('DESKTOP_NODE_FIRST_RESULT');text('DESKTOP_NODE_PID='+process.pid);"}
          else if(!evidence.includes('DESKTOP_NODE_42'))cell={id:'desktop-node-second',code:"text('DESKTOP_NODE_'+desktopPlusTwo(desktopNative.count));desktopNative.count++;text(desktopNative.count);text(typeof process.env.OPENAI_API_KEY);"}
          if(cell){nativeNodeCalls++;assert.ok(nativeNodeCalls<=2,'same installed root cell must not replay');response.writeHead(200,{'content-type':'text/event-stream'});response.end('data: '+JSON.stringify({choices:[{index:0,delta:{role:'assistant',tool_calls:[{index:0,id:cell.id,type:'function',function:{name:'wb_node_repl',arguments:JSON.stringify({code:cell.code})}}]},finish_reason:'tool_calls'}],usage:{prompt_tokens:10,completion_tokens:5,total_tokens:15}})+'\n\ndata: [DONE]\n\n');return}
          assert.ok(evidence.includes('DESKTOP_NODE_42'),'second native cell really used first-cell object/function')
        }

        response.writeHead(200,{'content-type':'text/event-stream'})
        response.write(`data: ${JSON.stringify({choices:[{index:0,delta:{role:'assistant',content:'桌面固定模型：'},finish_reason:null}]})}\n\n`)
        setTimeout(()=>response.end(`data: ${JSON.stringify({choices:[{index:0,delta:{content:'任务已处理。'},finish_reason:'stop'}],usage:{prompt_tokens:10,completion_tokens:5,total_tokens:15}})}\n\ndata: [DONE]\n\n`),100)
        }catch(error){rejectFixture(error);if(!response.headersSent)response.writeHead(500,{'content-type':'application/json'});response.end(JSON.stringify({error:String(error)}))}
      })
    } else {
      response.setHeader('content-type','text/html; charset=utf-8')
      if(url.pathname==='/submit'){submitted.push(url.searchParams.get('q'));response.end('<title>桌面提交结果</title><h1>浏览器提交成功</h1>')}
      else if(url.pathname==='/upload-page')response.end('<title>桌面上传测试</title><style>input{position:absolute;left:40px;top:60px;width:250px;height:30px}button{position:absolute;left:40px;top:120px}</style><label>项目证据<input type="file" id="files"></label><button onclick="const fd=new FormData();fd.append(\'evidence\',files.files[0]);fetch(\'/upload-file\',{method:\'POST\',body:fd}).then(()=>document.title=\'桌面上传完成\')">提交文件</button>')
      else response.end('<title>桌面浏览器测试</title><style>input{position:absolute;left:40px;top:60px;width:200px;height:30px}</style><form action="/submit"><input name="q"><button style="position:absolute;left:40px;top:120px">提交</button></form>')
    }
  })
  fixture.listen(0,'127.0.0.1');await once(fixture,'listening')
  const base=`http://127.0.0.1:${fixture.address().port}`
  let app,backendPid,terminalPid,terminalChildPid,computerPid
  const launch=()=>electron.launch({...(process.env.DESKTOP_EXECUTABLE?{executablePath:process.env.DESKTOP_EXECUTABLE}:{}),args:[...(process.env.DESKTOP_EXECUTABLE?[]:[path.resolve(__dirname,'..')]),'--user-data',path.join(temp,'profile'),'--data',path.join(temp,'data'),'--workspace',workspace],env:{...process.env,SHELL:'/bin/sh',...(process.env.DESKTOP_TEST_MINIMAL_PATH?{PATH:'/usr/bin:/bin'}:{}),WORKBENCH_BIN:process.env.WORKBENCH_BIN || path.resolve(__dirname,'../../../codex-rs/target/debug/codex-workbench')},timeout:30000})
  const mainState=()=>app.evaluate(async({app})=>{
    const backend=process.mainModule.require(app.getAppPath()+'/src/backend.cjs').BackendHost.current
    return {address:backend.address,pid:backend.child.pid}
  })
  try {
    app=await launch();const page=await app.firstWindow();page.setDefaultTimeout(15000)
    const terminalInputTraffic=[]
    page.on('request',request=>{if(request.method()==='POST'&&/\/dev\/terminals\/[^/]+\/input/.test(request.url())){const body=request.postDataJSON();terminalInputTraffic.push({phase:'request',id:body.input_id,text:Buffer.from(body.data,'base64').toString('utf8'),root:body.root})}})
    page.on('response',response=>{if(response.request().method()==='POST'&&/\/dev\/terminals\/[^/]+\/input/.test(response.url()))terminalInputTraffic.push({phase:'response',id:response.request().postDataJSON().input_id,status:response.status()})})
    await page.waitForURL('app://workbench/index.html')
    const sandboxProbe=await page.evaluate(()=>new Promise((resolve,reject)=>{
      const frame=document.createElement('iframe');frame.sandbox='allow-scripts';frame.src='/mcp-app-proxy.html';const token='desktop-probe';
      const done=(result)=>{clearTimeout(timer);window.removeEventListener('message',receive);frame.remove();resolve(result)}
      const receive=event=>{if(event.source!==frame.contentWindow)return;if(event.data?.type==='nexus-mcp-app-proxy-ready')frame.contentWindow.postMessage({type:'nexus-mcp-app-init',token,html:'<script>(async()=>{let storage="escaped",api="escaped";try{top.localStorage.getItem("probe")}catch{storage="blocked"}try{await fetch("app://workbench/api/health")}catch{api="blocked"}parent.postMessage({probe:true,storage,api,preload:typeof window.workbenchDesktop},"*")})()<\/script>'},'*');else if(event.data?.token===token&&event.data.payload?.probe)done(event.data.payload)}
      const timer=setTimeout(()=>{frame.remove();window.removeEventListener('message',receive);reject(Error('Desktop MCP App proxy timed out'))},8000);window.addEventListener('message',receive);document.body.append(frame)
    }))
    assert.deepEqual(sandboxProbe,{probe:true,storage:'blocked',api:'blocked',preload:'undefined'})

    await page.getByLabel('描述你想完成的任务').waitFor()
    if(process.env.DESKTOP_THEME_ASSERT==='1'){
      await page.waitForFunction(()=>document.documentElement.style.getPropertyValue('--bg')==='#181818')
      const palette=await page.evaluate(()=>{const rgb=selector=>{const c=document.createElement('canvas').getContext('2d');c.fillStyle=getComputedStyle(document.querySelector(selector)).backgroundColor;c.fillRect(0,0,1,1);return [...c.getImageData(0,0,1,1).data].slice(0,3)},p=document.querySelector('.permission-trigger').getBoundingClientRect(),m=document.querySelector('.composer .model-button').getBoundingClientRect();return{surface:rgb('.workspace-surface'),composer:rgb('.composer'),modelOnRight:m.left>=p.right}})
      assert.deepEqual(palette,{surface:[24,24,24],composer:[54,54,54],modelOnRight:true});console.log('PASS: actual packaged theme surface/composer and right-side model placement')
    }
    if(process.env.DESKTOP_SPACING_ASSERT==='1'){
      await page.waitForFunction(()=>document.querySelector('.composer .draft-status')?.textContent==='草稿已保存')
      const spacing=await page.evaluate(()=>{const c=document.querySelector('.composer'),t=c.querySelector('textarea'),s=getComputedStyle(t);return{composer:c.getBoundingClientRect().height,editor:t.getBoundingClientRect().height,line:s.lineHeight,weight:getComputedStyle(document.documentElement).fontWeight,newChat:document.querySelector('.new-thread').getBoundingClientRect().height,buttons:[...c.querySelectorAll('.model-button,.permission-trigger,.submit-button')].map(n=>n.getBoundingClientRect().height)}})
      assert.deepEqual(spacing,{composer:98,editor:44,line:'20px',weight:'430',newChat:30,buttons:[28,28,28]});console.log('PASS: actual signed package sidebar/font/composer spacing')
    }
    if(process.env.DESKTOP_THREAD_MENU_ASSERT==='1'){
      await app.evaluate(({Menu})=>{global.__threadPopupOriginal=Menu.prototype.popup;Menu.prototype.popup=function(options){global.__threadPopupFacts={owner:options.window.id,labels:this.items.map(item=>item.label),icon:this.items[0].icon.getSize()};const leaf=this.items.find(item=>item.id==='copy').submenu.items[0];queueMicrotask(()=>{leaf.click();options.callback()})}})
      try{
        const selected=await page.evaluate(()=>window.workbenchDesktop.showThreadMenu({items:[{id:'rename',label:'重命名',icon:'pencil',accelerator:'Alt+CmdOrCtrl+R'},{id:'copy',label:'复制',submenu:[{id:'copy-cwd',label:'复制工作目录'}]},{id:'divider',type:'separator'},{id:'archive',label:'归档',enabled:false}],x:20,y:20}));assert.equal(selected,'copy-cwd')
        const facts=await app.evaluate(()=>global.__threadPopupFacts);assert.deepEqual(facts.labels,['重命名','复制','','归档']);assert.deepEqual(facts.icon,{width:16,height:16});assert.ok(Number.isInteger(facts.owner));await assert.rejects(()=>page.evaluate(()=>window.workbenchDesktop.showThreadMenu({items:[{id:'bad',label:'x',role:'quit'}]})),/菜单|无效/)
        console.log('PASS: actual packaged preload/validated IPC/native Menu nested selection and template icon; OS popup callback controlled by test')
      }finally{await app.evaluate(({Menu})=>{Menu.prototype.popup=global.__threadPopupOriginal;delete global.__threadPopupOriginal;delete global.__threadPopupFacts})}
    }
    if(process.platform==='darwin')assert.deepEqual(await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows()[0].getWindowButtonPosition()),{x:16,y:15})
    const chrome=await page.locator('.workspace-header').boundingBox();assert.equal(chrome.y,0);assert.equal(chrome.height,44)
    assert.equal(await page.locator('.workspace-sidebar-toggle').evaluate(node=>{const r=node.getBoundingClientRect();return node.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}),true,'native titlebar must not cover the sidebar toggle')
    const state=await mainState();backendPid=state.pid
    const buildInfo=await page.evaluate(()=>window.workbenchDesktop.getInfo())
    if(process.env.DESKTOP_EXECUTABLE){assert.equal(buildInfo.build.verification,'verified');assert.match(buildInfo.build.buildId,/^[a-f0-9]{64}$/);if(buildInfo.build.reference)assert.match(buildInfo.build.reference.asarSha256,/^[a-f0-9]{64}$/)}else assert.equal(buildInfo.build.verification,'development')
    assert.equal((await fetch(state.address+'/api/health')).status,403,'renderer does not know the private API token')
    assert.equal(await page.evaluate(()=>typeof window.require),'undefined')
    assert.equal(await page.evaluate(()=>typeof window.process),'undefined')
    assert.deepEqual(await page.evaluate(()=>Object.keys(window.workbenchDesktop).sort()),['showThreadMenu','cancelThreadMenu','openThreadWorkspace','threadWorkspaceOperation','getInfo','editors','onBeforeQuit','onOpenProject','onOpenThread','onStatus','pickDirectory','retryBackend','notifications','updates','openRemoteWindow','shortcuts','onShortcutsChanged','onCommand','openChatWindow','windowState','showWindow','registerMcpDeviceView','unregisterMcpDeviceView','voiceLease','onVoiceStop','companion','onCompanionChanged'].sort())
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.updates())).available,process.env.DESKTOP_EXPECT_SIGNED==='1')
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.notifications())).mode,'background')
    await assert.rejects(page.evaluate(()=>window.workbenchDesktop.openRemoteWindow({profile_id:'unregistered',host_id:'unknown',generation:'old',origin:'http://127.0.0.1:1234',url:'http://127.0.0.1:1234/'})))
    // Actual startup recovery UI, with only the native chooser's returned
    // selection stubbed. The configured data directory must remain fixed.
    await app.evaluate(({dialog},selection)=>{dialog.showOpenDialog=async(_owner,options)=>{globalThis.dataPickerOptions=options;return selection}}, {canceled:true,filePaths:[]})
    await assert.rejects(page.evaluate(()=>window.workbenchDesktop.pickDirectory('invalid')))
    await page.goto('app://workbench/desktop/startup.html')
    await page.getByRole('button',{name:'重新确认原数据目录访问',exact:true}).waitFor({state:'hidden'})
    await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows()[0].webContents.send('desktop:status',{state:'offline',message:'fixture file access unavailable'}))
    await page.getByRole('button',{name:'重新确认原数据目录访问',exact:true}).click()
    await page.waitForFunction(()=>!document.querySelector('#data-access').disabled)
    assert.equal(new URL(page.url()).pathname,'/desktop/startup.html','cancelling must not restart')
    await app.evaluate(({dialog},directory)=>{dialog.showOpenDialog=async()=>({canceled:false,filePaths:[directory]})},workspace)
    await page.getByRole('button',{name:'重新确认原数据目录访问',exact:true}).click()
    await page.getByText(/请选择原数据目录/).waitFor()
    await app.evaluate(({dialog},directory)=>{dialog.showOpenDialog=async(_owner,options)=>{globalThis.dataPickerOptions=options;return{canceled:false,filePaths:[directory]}}},buildInfo.dataDir)
    await page.getByRole('button',{name:'重新确认原数据目录访问',exact:true}).click()
    await page.getByLabel('描述你想完成的任务').waitFor()
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.getInfo())).dataDir,buildInfo.dataDir)
    assert.equal((await app.evaluate(()=>globalThis.dataPickerOptions)).defaultPath,buildInfo.dataDir)
    backendPid=(await mainState()).pid
    const response=await page.evaluate(base=>fetch('/api/model-settings',{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify({provider:'fixture',model:'desktop-fixture',base_url:base+'/v1',protocol:'chat',supports_images:true,streaming:true,context_tokens:32000,output_tokens:8192})}).then(response=>response.status),base)
    assert.equal(response,200)
    const nodeHealth=await page.evaluate(()=>fetch('/api/health').then(response=>response.json()));if(process.platform==='darwin'){assert.equal(nodeHealth.node_repl.available,true);assert.equal(nodeHealth.node_repl.sandbox,'macOS-seatbelt-deny-default');assert.equal(nodeHealth.node_repl.limits.heap_memory_hard_limit,false)}else assert.equal(nodeHealth.node_repl.available,false)
    await page.reload();await page.locator('.composer .draft-status').getByText('草稿已保存',{exact:true}).waitFor();await useNativeTools(page);await page.getByLabel('描述你想完成的任务').fill('验证桌面客户端流式任务')
    try{await page.getByRole('button',{name:'发送任务',exact:true}).click()}catch(error){console.error('isolated desktop composer diagnostic',await page.evaluate(()=>({textarea:[...document.querySelectorAll('textarea[aria-label="描述你想完成的任务"]')].map(node=>({value:node.value,disabled:node.disabled,visible:!!node.getClientRects().length})),send:[...document.querySelectorAll('button[aria-label="发送任务"]')].map(node=>({disabled:node.disabled})),draft:[...document.querySelectorAll('.draft-status')].map(node=>node.textContent),errors:[...document.querySelectorAll('[role="alert"],.dev-notice,.history-loading')].map(node=>node.textContent),scope:document.querySelector('[data-shell-scope]')?.getAttribute('data-shell-scope')})));if(process.env.DESKTOP_SCREENSHOT_PATH)await page.screenshot({path:process.env.DESKTOP_SCREENSHOT_PATH});throw error}
    await Promise.race([page.getByText('桌面固定模型：任务已处理。',{exact:true}).waitFor(),fixtureFailure])
    if(process.platform==='darwin'){assert.equal(nativeNodeCalls,2);assert.ok(nativeNodePid,'actual installed Node worker PID returned from sandbox');for(let attempts=0;attempts<60;attempts++){try{process.kill(nativeNodePid,0)}catch{break}await new Promise(resolve=>setTimeout(resolve,50))}assert.throws(()=>process.kill(nativeNodePid,0),'root completion reaps its own installed Electron Node worker')}else assert.equal(nativeNodeCalls,0)
    const thread=await page.evaluate(()=>localStorage.getItem('agent-thread'))
    // Real native windows and the actual preload authority, using this fixture's
    // chat only. No microphone, screen capture or external account is involved.
    const shortcuts=await page.evaluate(()=>window.workbenchDesktop.shortcuts())
    assert.equal(shortcuts.commands.filter(command=>command.global).length,3)
    const disabledShortcuts=await page.evaluate(commands=>window.workbenchDesktop.shortcuts({bindings:Object.fromEntries(commands.filter(command=>command.global).map(command=>[command.id,''])),appshotDestination:'current'}),shortcuts.commands)
    assert.deepEqual(disabledShortcuts.registered,[])
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.companion())).mode,'off')
    const companionOpened=app.waitForEvent('window')
    await page.evaluate(()=>window.workbenchDesktop.companion({mode:'cat'}))
    const companionPage=await companionOpened;await companionPage.waitForURL(/\/companion\.html$/)
    await companionPage.getByRole('button',{name:'打开伴侣控制'}).waitFor()
    assert.equal(await companionPage.evaluate(()=>typeof window.workbenchDesktop),'undefined')
    assert.equal(await companionPage.evaluate(()=>typeof window.process),'undefined')
    assert.equal(await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows().find(win=>win.webContents.getURL().endsWith('/companion.html')).isAlwaysOnTop()),true)
    const companionClosed=companionPage.waitForEvent('close');await page.evaluate(()=>window.workbenchDesktop.companion({mode:'off'}));await companionClosed
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.companion())).mode,'off')
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.windowState({alwaysOnTop:true}))).alwaysOnTop,true)
    assert.equal((await page.evaluate(()=>window.workbenchDesktop.windowState({alwaysOnTop:false}))).alwaysOnTop,false)
    const opened=app.waitForEvent('window')
    await page.evaluate(threadId=>window.workbenchDesktop.openChatWindow({threadId,mode:'chat'}),thread)
    const chat=await opened;await chat.waitForURL('app://workbench/index.html?window=chat')
    assert.equal((await chat.evaluate(()=>window.workbenchDesktop.getInfo())).initialThread,thread)
    assert.equal((await chat.evaluate(()=>window.workbenchDesktop.getInfo())).windowMode,'chat')
    assert.equal(await chat.evaluate(()=>typeof window.process),'undefined')
    await chat.getByLabel('描述你想完成的任务').waitFor()
    await assert.rejects(page.evaluate(()=>window.workbenchDesktop.registerMcpDeviceView({id:'unregistered',projectId:'default',threadId:'missing',viewId:'missing',policyDigest:'missing',generation:'missing'})))
    const closed=chat.waitForEvent('close');await chat.close();await closed
    if(process.platform==='darwin') {
      await workspaceAction(page,'桌面')
      const nativePanel=page.getByRole('complementary',{name:'原生桌面面板'})
      await nativePanel.getByLabel('桌面应用').waitFor()
      const native=await page.evaluate(thread=>fetch(`/api/computer/${thread}?workspace_id=default`).then(r=>r.json()),thread)
      assert.equal(native.result.available,true,'desktop contains its own compiled native helper')
      assert.equal(typeof native.result.permissions.screen_capture,'boolean')
      assert.equal(native.result.busy,false)
      computerPid=native.result.permissions.pid;assert.ok(computerPid)
      const driver=await app.evaluate(({app})=>process.mainModule.require(app.getAppPath()+'/src/backend.cjs').BackendHost.current.options.computerHelper)
      assert.match(execFileSync('/bin/ps',['-p',String(computerPid),'-o','comm='],{encoding:'utf8'}),/nexus-computer-use/)
      assert.equal(await fs.realpath(driver),await fs.realpath(execFileSync('/bin/ps',['-p',String(computerPid),'-o','comm='],{encoding:'utf8'}).trim()))
      const granted=await page.evaluate(thread=>fetch(`/api/computer/${thread}/allow`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({workspace_id:'default',app_id:'fixture.unopened.app',enabled:true})}).then(r=>r.json()),thread)
      assert.equal(granted.ok,true)
      const persistent=await page.evaluate(thread=>fetch(`/api/computer/${thread}/allow`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({workspace_id:'default',app_id:'fixture.always.app',name:'持久授权测试应用',scope:'always',enabled:true})}).then(r=>r.json()),thread)
      assert.equal(persistent.ok,true)
      await nativePanel.getByRole('button',{name:'关闭桌面面板',exact:true}).click()
    }
    await page.evaluate(()=>localStorage.setItem('desktop-test-persist','saved'))
    await app.evaluate(({dialog},directory)=>{dialog.showOpenDialog=async()=>({canceled:false,filePaths:[directory]})},workspace)
    await page.getByRole('button',{name:'打开项目文件夹',exact:true}).click()
    await page.getByRole('dialog',{name:'创建项目',exact:true}).getByRole('button',{name:'添加',exact:true}).click()
    await page.locator('.project-source-path small').getByText(workspace,{exact:true}).waitFor()
    assert.equal(await page.getByLabel('项目名称',{exact:true}).inputValue(),path.basename(workspace))
    await page.getByRole('button',{name:'取消',exact:true}).click()
    // Developer panels use the same private app:// API proxy and real PTY.
    await fs.writeFile(path.join(workspace,'desktop-edit.txt'),'original\n')
    const git=(...args)=>execFileSync('git',args,{cwd:workspace,encoding:'utf8'})
    git('init');git('config','user.name','Desktop fixture');git('config','user.email','fixture@example.invalid');git('add','desktop-edit.txt');git('commit','-m','fixture')
    await openContent(page,'文件')
    await page.locator('.explorer-entry').filter({hasText:'desktop-edit.txt'}).click()
    const editor=page.getByRole('textbox',{name:'编辑文件 desktop-edit.txt'})
    await editor.click();await page.keyboard.press('ControlOrMeta+End');await page.keyboard.type('desktop edit');await page.keyboard.press('ControlOrMeta+s')
    await page.getByRole('status').getByText('已保存',{exact:true}).waitFor()
    assert.equal(await fs.readFile(path.join(workspace,'desktop-edit.txt'),'utf8'),'original\ndesktop edit')
    await openContent(page,'Git / 评审')
    await page.locator('.review-tree-row').filter({hasText:'desktop-edit.txt'}).click()
    await page.locator('.diff-line--add').getByText('desktop edit',{exact:true}).waitFor()
    await page.getByRole('button',{name:'暂存此块',exact:true}).click()
    await reviewSource(page,'已暂存');await page.locator('.review-tree-row[data-path="desktop-edit.txt"]').click()
    await Promise.all([page.waitForResponse(response=>response.url().includes('/git/hunk')&&response.request().method()==='POST'&&response.ok()),page.getByRole('button',{name:'取消暂存此块',exact:true}).click()]);assert.equal(git('diff','--cached'),'')
    await reviewSource(page,'已提交');await page.locator('.review-tree-row').filter({hasText:'desktop-edit.txt'}).click();await page.locator('.diff-line--add').getByText('original',{exact:true}).waitFor();await reviewFileAction(page,'desktop-edit.txt','交给 Codex 审查');await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('read_git_review'))
    await toggleTerminal(page)
    await page.locator('.terminal-panel').waitFor()
    await page.waitForFunction(()=>/[$%#]/.test(document.querySelector('.xterm-screen')?.textContent||''))
    await page.getByRole('button',{name:'新建终端',exact:true}).click();await page.waitForFunction(()=>document.querySelector('[role=tab][aria-selected=true]')?.textContent==='Shell 2'||Array.from(document.querySelectorAll('[role=tab][aria-selected=true]')).some(node=>node.textContent==='Shell 2'))
    await page.locator('.xterm-helper-textarea').focus()
    await page.keyboard.type("echo $$ > terminal.pid; sleep 120 & echo $! > terminal-child.pid; printf '%s%s\\n' '桌面终端' '成功'")
    const enterFlushed=page.waitForResponse(response=>response.request().method()==='POST'&&/\/dev\/terminals\/[^/]+\/input/.test(response.url())&&Buffer.from(response.request().postDataJSON().data,'base64').toString()==='\r')
    await page.keyboard.press('Enter');const enterResponse=await enterFlushed;assert.equal(enterResponse.status(),200,'terminal Enter input was accepted after queued command bytes');assert.match(enterResponse.request().postDataJSON().input_id,/^[a-f0-9-]{36}$/);assert.equal((await enterResponse.json()).accepted,true)
    await page.waitForFunction(()=>document.querySelector('.xterm-screen')?.textContent.includes('桌面终端成功'))
    const typography=await page.evaluate(()=>{const style=getComputedStyle(document.querySelector('.shell-pane--bottom .xterm-rows')),ctx=document.createElement('canvas').getContext('2d');ctx.font=`${style.fontSize} ${style.fontFamily}`;return{font:style.fontFamily,size:parseFloat(style.fontSize),w:ctx.measureText('W').width,i:ctx.measureText('i').width,letterSpacing:parseFloat(style.letterSpacing)||0}})
    assert.equal(typography.size,14);assert.ok(Math.abs(typography.w-typography.i)<.05,'Electron terminal uses equal-width glyphs');assert.ok(Math.abs(typography.letterSpacing)<.6,'Electron terminal has no proportional-font tracking');console.log('Electron terminal typography',JSON.stringify(typography))
    const terminalView=page.locator('.shell-pane--bottom .terminal-content'),terminalIdentity=await terminalView.getAttribute('data-terminal-id');await page.getByRole('button',{name:'最大化终端面板',exact:true}).click();await page.getByRole('button',{name:'恢复终端面板',exact:true}).waitFor();assert.equal(await terminalView.getAttribute('data-terminal-id'),terminalIdentity);await page.getByRole('button',{name:'恢复终端面板',exact:true}).click();await page.getByRole('button',{name:'最大化终端面板',exact:true}).waitFor()
    for(let attempts=0;attempts<50;attempts++){try{terminalPid=Number(await fs.readFile(path.join(workspace,'terminal.pid'),'utf8'));terminalChildPid=Number(await fs.readFile(path.join(workspace,'terminal-child.pid'),'utf8'));if(terminalPid&&terminalChildPid)break}catch{}await new Promise(resolve=>setTimeout(resolve,50))}
    if(!terminalPid||!terminalChildPid){console.error('isolated PTY diagnostic',{workspace,files:await fs.readdir(workspace),traffic:terminalInputTraffic,window:await app.evaluate(({BrowserWindow})=>({focused:BrowserWindow.getAllWindows()[0].isFocused(),visible:BrowserWindow.getAllWindows()[0].isVisible()})),renderer:await page.evaluate(async thread=>{const prefix=`/api/runtime/projects/default/dev/terminals`;const list=await fetch(`${prefix}?thread_id=${encodeURIComponent(thread)}`).then(r=>r.json());const selected=document.querySelector('.terminal-content')?.getAttribute('data-terminal-id');const output=selected?await fetch(`${prefix}/${encodeURIComponent(selected)}?thread_id=${encodeURIComponent(thread)}&after=0`).then(r=>r.json()):null;return{focused:document.hasFocus(),active:document.activeElement?.className,selected,list,output:output?{...output,chunks:output.chunks?.map(chunk=>({...chunk,data:undefined,text:atob(chunk.data)}))}:null,alerts:[...document.querySelectorAll('[role="alert"]')].map(node=>node.textContent),screen:document.querySelector('.xterm-screen')?.textContent}},thread)});if(process.env.DESKTOP_SCREENSHOT_PATH)await page.screenshot({path:process.env.DESKTOP_SCREENSHOT_PATH})}
    assert.ok(terminalPid&&terminalChildPid,'terminal command reached the actual shell')
    await page.getByRole('tab',{name:'Shell 2',exact:true}).click({button:'right'});await page.getByRole('menuitem',{name:'引用终端输出',exact:true}).click();await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('read_user_terminal'))
    await page.getByRole('button',{name:'隐藏终端',exact:true}).click()
    await workspaceAction(page,'浏览器')
    const panel=page.getByRole('complementary',{name:'工作台浏览器'})
    await panel.getByRole('button',{name:'人工接管',exact:true}).click()
    await panel.getByLabel('浏览器地址').fill(base+'/form')
    await panel.getByRole('button',{name:'打开',exact:true}).click()
    const image=panel.getByAltText('当前浏览器页面')
    const ready=async()=>{await image.waitFor();await page.waitForFunction(()=>{const img=document.querySelector('.browser-screen img');return img?.complete && img.naturalWidth>0 && !document.querySelector('[aria-label="向浏览器输入文字"]')?.disabled})}
    await ready();const width=await image.evaluate(image=>image.getBoundingClientRect().width)
    await image.click({position:{x:80/1280*width,y:75/1280*width}});await ready()
    await panel.getByLabel('向浏览器输入文字').fill('桌面玉观音');await panel.getByRole('button',{name:'输入',exact:true}).click();await ready()
    await panel.getByRole('button',{name:'Enter',exact:true}).click();await panel.locator('header strong').filter({hasText:'桌面提交结果'}).waitFor();await ready()
    assert.deepEqual(submitted,['桌面玉观音'],'browser service runs on Electron bundled Node')
    await panel.getByLabel('浏览器地址').fill(base+'/upload-page');await panel.getByRole('button',{name:'新建浏览器标签',exact:true}).click();await panel.locator('header strong').filter({hasText:'桌面上传测试'}).waitFor();await ready();assert.equal(await panel.locator('.browser-tabs>div').count(),2)
    await panel.getByRole('button',{name:'上传项目文件',exact:true}).click();const picker=page.getByRole('dialog',{name:'选择上传的项目文件'});await picker.getByLabel('desktop-edit.txt',{exact:true}).check();await picker.getByRole('button',{name:'上传所选文件',exact:true}).click();await picker.waitFor({state:'hidden'});await ready();const uploadWidth=await image.evaluate(i=>i.getBoundingClientRect().width);await image.click({position:{x:80/1280*uploadWidth,y:130/1280*uploadWidth}});await panel.locator('header strong').filter({hasText:'桌面上传完成'}).waitFor();await ready();assert.equal(uploaded.length,1);assert.match(uploaded[0],/original\ndesktop edit/)
    const displayedFrame=await image.getAttribute('src');await panel.getByRole('button',{name:'截图交给助手',exact:true}).click();await page.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value.includes('我选择的浏览器截图'));await page.locator('.composer .attachment-chip').waitFor();await page.locator('.composer .draft-status').getByText('草稿已保存',{exact:true}).waitFor()
    const frozenFrame=await page.evaluate(async thread=>{const prefix='/api/runtime/projects/default/dev',query=`?thread_id=${encodeURIComponent(thread)}`,draft=await fetch(`${prefix}/drafts/composer${query}`).then(r=>r.json());return fetch(`${prefix}/attachments/${draft.data.attachments[0].id}${query}`).then(r=>r.json())},thread);assert.equal(frozenFrame.image_url,displayedFrame,'referencing freezes the actual displayed bytes')
    await panel.getByRole('button',{name:'关闭标签 桌面上传完成',exact:true}).click();await ready();assert.equal(await panel.locator('.browser-tabs>div').count(),1)

    await page.evaluate(()=>window.open('file:///etc/passwd','_blank'))
    assert.equal(await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows().length),1)
    if(process.platform==='darwin'){await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows()[0].close());assert.equal(await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows()[0].isVisible()),false);process.kill(backendPid,0);await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows()[0].show())}
    if(process.env.DESKTOP_SCREENSHOT_PATH)await page.screenshot({path:process.env.DESKTOP_SCREENSHOT_PATH})
    if(process.env.DESKTOP_PROJECT_PERMISSIONS_ASSERT==='1'){
      await page.locator('.permission-trigger').click()
      await page.getByRole('menuitemradio').filter({hasText:'完全访问'}).click()
      const saved=page.waitForResponse(response=>response.url().endsWith('/permissions')&&response.request().method()==='PATCH')
      await page.getByRole('button',{name:'批准并启用',exact:true}).click();assert.equal((await saved).status(),200)
      await page.getByRole('button',{name:'权限：完全访问',exact:true}).waitFor()
      await page.getByRole('button',{name:'新聊天',exact:true}).click()
      assert.equal(await page.evaluate(()=>localStorage.getItem('agent-thread')),null)
      await page.getByRole('button',{name:'权限：完全访问',exact:true}).waitFor()
      const showSidebar=page.getByRole('button',{name:'显示侧边栏',exact:true});if(await showSidebar.count())await showSidebar.click()
      await page.locator(`[data-thread-id="${thread}"] .thread-row`).click()
      // Existing PTY subscriptions stay live; wait for permission readiness below.
      await page.reload({waitUntil:'domcontentloaded'})
      await page.getByRole('button',{name:'权限：完全访问',exact:true}).waitFor()
      assert.equal(await page.evaluate(()=>localStorage.getItem('agent-thread')),thread)
    }
    await openContent(page,'文件')
    await page.getByRole('textbox',{name:'编辑文件 desktop-edit.txt'}).click();await page.keyboard.press('ControlOrMeta+End');await page.keyboard.type(' 未保存文件草稿')
    await chatView(page,false)
    await page.getByLabel('描述你想完成的任务').fill('退出前未发送的输入草稿')
    await page.evaluate(()=>window.workbenchDesktop.companion({mode:'cat'}));await page.waitForFunction(()=>JSON.parse(localStorage.getItem('nexus:appearance:v1')||'{}').companion==='cat')
    await app.close();app=undefined
    assert.throws(()=>process.kill(backendPid,0),'quit cleans up the owned Rust backend')
    if(computerPid)assert.throws(()=>process.kill(computerPid,0),'quit cleans up the owned native helper')
    for(let attempts=0;attempts<40;attempts++){let alive=false;for(const pid of [terminalPid,terminalChildPid]){try{process.kill(pid,0);alive=true}catch{}}if(!alive)break;await new Promise(resolve=>setTimeout(resolve,50))}
    assert.throws(()=>process.kill(terminalPid,0),'quit cleans up the terminal shell')
    assert.throws(()=>process.kill(terminalChildPid,0),'quit cleans up terminal jobs')
    app=await launch();const restored=await app.firstWindow();await restored.waitForURL('app://workbench/index.html');await restored.getByText('桌面固定模型：任务已处理。',{exact:true}).waitFor()
    if(process.env.DESKTOP_PROJECT_PERMISSIONS_ASSERT==='1'){
      await restored.getByRole('button',{name:'权限：完全访问',exact:true}).waitFor()
      const preset=await restored.evaluate(async()=>{const value=await fetch('/api/runtime/projects').then(response=>response.json());return value.projects.find(project=>project.id==='default').permission_preset})
      assert.deepEqual(preset,{permission_mode:'full-access',full_access_approved:true})
      console.log('PASS: real Electron project permission confirmation/new-chat/reload and full app/backend restart persistence')
    }
    assert.equal(await restored.evaluate(()=>localStorage.getItem('agent-thread')),thread)
    assert.equal(await restored.evaluate(()=>localStorage.getItem('desktop-test-persist')),'saved')
    assert.equal((await restored.evaluate(()=>window.workbenchDesktop.companion())).mode,'cat')
    await restored.waitForFunction(()=>JSON.parse(localStorage.getItem('nexus:appearance:v1')||'{}').companion==='cat')
    await restored.reload({waitUntil:'domcontentloaded'})
    await restored.getByText('桌面固定模型：任务已处理。',{exact:true}).waitFor()
    assert.equal((await restored.evaluate(()=>window.workbenchDesktop.companion())).mode,'cat')
    await restored.evaluate(()=>window.workbenchDesktop.companion({mode:'off'}))
    await restored.locator('.shell-tab[data-route-kind=editor] [role=tab]').first().waitFor()
    assert.equal(await restored.locator('.terminal-content').count(),0,'backend restart must not invent replacement PTYs')
    if(process.platform==='darwin') {
      const native=await restored.evaluate(thread=>fetch(`/api/computer/${thread}?workspace_id=default`).then(r=>r.json()),thread)
      assert.deepEqual(native.result.session_apps,[],'temporary grants expire on restart')
      assert.deepEqual(native.result.allowed_apps,['fixture.always.app'],'always grants survive restart')
      assert.equal(native.result.always_apps[0].name,'持久授权测试应用')
      await workspaceAction(restored,'桌面')
      const nativePanel=restored.getByRole('complementary',{name:'原生桌面面板'})
      await nativePanel.getByRole('button',{name:'撤销始终允许 持久授权测试应用',exact:true}).click()
      await nativePanel.getByText('尚无始终允许的应用',{exact:true}).waitFor()
      const revoked=await restored.evaluate(thread=>fetch(`/api/computer/${thread}?workspace_id=default`).then(r=>r.json()),thread)
      assert.deepEqual(revoked.result.allowed_apps,[])
      await nativePanel.getByRole('button',{name:'关闭桌面面板',exact:true}).click()
    }
    await restored.waitForFunction(()=>document.querySelector('textarea[aria-label="描述你想完成的任务"]')?.value==='退出前未发送的输入草稿')
    await openContent(restored,'文件')
    await restored.getByRole('textbox',{name:'编辑文件 desktop-edit.txt'}).waitFor()
    assert.match(await restored.getByRole('textbox',{name:'编辑文件 desktop-edit.txt'}).innerText(),/未保存文件草稿/)
    assert.equal(await fs.readFile(path.join(workspace,'desktop-edit.txt'),'utf8'),'original\ndesktop edit')

    console.log('PASS: real Electron/Rust launch, private API, renderer isolation, native helper identity/status/quit, persistent grants/restart/revoke and temporary grant expiry, native picker bridge, stream, actual sandboxed installed Electron native Node two-cell persistence/root cleanup, bundled Node browser input, window hide, quit cleanup and stable-origin relaunch/history')
  }finally{if(app)await app.close();for(const pid of [terminalPid,terminalChildPid])if(pid){try{process.kill(pid,'SIGKILL')}catch{}}fixture.close();await fs.rm(temp,{recursive:true,force:true})}
})().catch(error=>{console.error(error);process.exitCode=1})
