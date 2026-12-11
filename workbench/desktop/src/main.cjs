const {app,BrowserWindow,Menu,dialog,ipcMain,protocol,session,shell,screen,Notification,autoUpdater,globalShortcut,nativeImage}=require('electron')
const path=require('node:path')
const fs=require('node:fs')
const {BackendHost}=require('./backend.cjs')
const {createProtocol}=require('./protocol.cjs')
const {APP_URL,parseArgs,readSettings,saveSettings,runtimePaths,externalUrl,trustedPage,parseDeepLink,trustedDownload}=require('./config.cjs')
const {DesktopNotifications,notificationPreferences}=require('./notifications.cjs')
const {DesktopUpdates,updateFeed}=require('./updates.cjs')
const {readBuildIdentityAsync}=require('./build-identity.cjs')
const {verifiedConnection,flushRemote}=require('./remote-windows.cjs')
const {DesktopShortcuts,shortcutPreferences}=require('./shortcuts.cjs')
const {McpDeviceGrants}=require('./mcp-device-grants.cjs')
const {DesktopVoiceOwner}=require('./voice-owner.cjs')
const {DesktopCompanion}=require('./companion-window.cjs')
const {ExternalEditors}=require('./external-editors.cjs')
const {DesktopThreadMenu}=require('./thread-menu.cjs')
const {ThreadWorkspaceTargets}=require('./thread-workspace.cjs')
const {DesktopEventsStream}=require('./events-stream.cjs')

app.setName('NEXUS Workbench')
const cli=parseArgs(process.argv.slice(app.isPackaged?1:2))
const userData=cli.user_data || path.join(app.getPath('appData'),'NEXUS Workbench')
fs.mkdirSync(userData,{recursive:true,mode:0o700});app.setPath('userData',userData)
protocol.registerSchemesAsPrivileged([{scheme:'app',privileges:{standard:true,secure:true,supportFetchAPI:true,stream:true,corsEnabled:true}}])
let window,lastLocalWindow,backend,booting,quitting=false,uiReady=false
let installUpdate=false,quitApproved=false,companionRestored=false
let navigation=Promise.resolve()
let draftFlush
const remoteWindows=new Map()
const chatWindows=new Map()
const threadMenus=new DesktopThreadMenu({Menu,nativeImage})
const mcpDevices=new McpDeviceGrants(path=>backend.fetch(path,{signal:AbortSignal.timeout(5000)}))
const voiceOwners=new DesktopVoiceOwner((path,request)=>backend.fetch(path,request))
function localWindow(contents){if(window?.webContents===contents)return window;return [...chatWindows.keys()].find(win=>!win.isDestroyed()&&win.webContents===contents)}
function activeLocalWindow(){return localWindow(BrowserWindow.getFocusedWindow()?.webContents)||(!lastLocalWindow?.isDestroyed()?lastLocalWindow:undefined)||window}
async function openChatWindow(request={}){
  if(quitting||state.state!=='ready')throw Error('工作台尚未就绪')
  const mode=request.mode==='quick'?'quick':'chat',threadId=request.threadId
  if(threadId!==undefined&&!/^[A-Za-z0-9_-]{1,160}$/.test(threadId))throw Error('聊天标识无效')
  if(chatWindows.size>=8)throw Error('请先关闭不用的聊天窗口')
  if(mode==='quick'){const existing=[...chatWindows.entries()].find(([win,meta])=>meta.mode==='quick'&&!win.isDestroyed());if(existing){if(threadId&&existing[1].threadId!==threadId){if(!await flushRemote(existing[0]))throw Error('快捷聊天草稿尚未保存，请先处理后切换');existing[1].threadId=threadId;existing[0].webContents.send('desktop:open-thread',threadId)}existing[0].show();existing[0].focus();return}}
  const chat=new BrowserWindow({width:mode==='quick'?640:1100,height:mode==='quick'?650:850,minWidth:560,minHeight:440,title:mode==='quick'?'NEXUS · 快捷聊天':'NEXUS · 聊天',alwaysOnTop:request.alwaysOnTop===true,webPreferences:{preload:path.join(__dirname,'preload.cjs'),nodeIntegration:false,contextIsolation:true,sandbox:true,webSecurity:true,webviewTag:false}})
  chatWindows.set(chat,{mode,threadId});chat.on('focus',()=>{lastLocalWindow=chat})
  const chatContents=chat.webContents
  chat.webContents.on('will-navigate',(event,url)=>{if(!trustedPage(url)){event.preventDefault();const external=externalUrl(url);if(external)void shell.openExternal(external)}})
  chat.webContents.setWindowOpenHandler(({url})=>{const external=externalUrl(url);if(external)void shell.openExternal(external);return{action:'deny'}})
  chat.webContents.on('will-attach-webview',event=>event.preventDefault())
  let closing=false,flushing=false
  chat.on('close',event=>{if(quitApproved||closing)return;event.preventDefault();if(flushing||quitting)return;flushing=true;void(async()=>{try{if(await flushRemote(chat)){closing=true;chat.close()}else await dialog.showMessageBox(chat,{message:'聊天草稿尚未保存，已保留窗口。',detail:'请保存、解决冲突或另存产物，再关闭窗口。'})}finally{flushing=false}})()})
  chat.on('closed',()=>{mcpDevices.clear(chatContents);void voiceOwners.clear(chatContents);chatWindows.delete(chat)})
  await chat.loadURL(APP_URL+'?window='+mode)
}
function dispatchCommand(command){
  if(quitting)return
  if(command==='quick-chat'){void openChatWindow({mode:'quick'}).catch(error=>{showWindow();void dialog.showMessageBox(window,{message:error.message})});return}
  const target=activeLocalWindow();if(!target||target.isDestroyed())return
  target.webContents.send('desktop:command',{command,nonce:require('node:crypto').randomUUID(),appshotDestination:shortcuts.preferences.appshotDestination})
  // Preserve the real foreground app until an explicit Appshot is captured.
  if(command!=='appshot'){target.show();target.focus()}
}
async function settleRemoteDrafts(remote){
  if(await flushRemote(remote))return true
  if(remote.isDestroyed())return true
  const answer=await dialog.showMessageBox(remote,{message:'远程草稿尚未保存。',detail:'连接可能已断开。请先复制草稿或下载未保存产物；只有确认另存后再关闭，才能保留这些内容。',buttons:['保留窗口','已另存，关闭窗口'],defaultId:0,cancelId:0})
  return answer.response===1
}
async function openRemoteWindow(connection){
  const response=await backend.fetch('/api/remote-hosts',{signal:AbortSignal.timeout(5000)})
  if(!response.ok)throw Error('无法核对远程会话')
  const registry=await response.json()
  const verified=verifiedConnection(connection,[...(registry.profiles||[]),...(registry.nested_connections||[])])
  const existing=remoteWindows.get(verified.key)
  if(existing&&!existing.isDestroyed()){const thread=new URL(verified.url).searchParams.get('thread');if(thread){if(!await flushRemote(existing))throw Error('远程草稿尚未保存，请先在远端保存后切换聊天');await existing.loadURL(verified.origin+'/?thread='+encodeURIComponent(thread))}existing.show();existing.focus();return}
  if(remoteWindows.size>=8)throw Error('请先关闭不用的远程窗口')
  const remote=new BrowserWindow({width:1440,height:1000,minWidth:900,minHeight:620,title:`NEXUS · ${verified.name}`,webPreferences:{partition:`remote-${verified.key}`,nodeIntegration:false,contextIsolation:true,sandbox:true,webSecurity:true,webviewTag:false}})
  remoteWindows.set(verified.key,remote)
  const own=url=>{try{return new URL(url).origin===verified.origin}catch{return false}}
  const loopback=url=>{try{const host=new URL(url).hostname;return host==='localhost'||host.endsWith('.localhost')||host==='127.0.0.1'||host==='[::1]'}catch{return false}}
  async function openNested(url){
    if(remote.isDestroyed()||quitting||remoteWindows.get(verified.key)!==remote)return
    const reply=await backend.fetch('/api/remote-hosts/nested-open',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({parent_profile_id:connection.profile_id,parent_generation:connection.generation,url}),signal:AbortSignal.timeout(5000)})
    const value=await reply.json();if(!reply.ok)throw Error(value.detail||'下级远程连接未登记或已失效')
    if(remote.isDestroyed()||quitting||remoteWindows.get(verified.key)!==remote)return
    await openRemoteWindow(value)
  }
  const openOutside=url=>{if(loopback(url)){void openNested(url).catch(error=>{if(!remote.isDestroyed()&&!quitting)void dialog.showMessageBox(remote,{message:'无法打开下级远程会话',detail:error.message})});return}const external=externalUrl(url);if(external)void shell.openExternal(external)}
  remote.webContents.on('will-navigate',(event,url)=>{if(!own(url)){event.preventDefault();openOutside(url)}})
  remote.webContents.on('will-redirect',(event,url)=>{if(!own(url))event.preventDefault()})
  remote.webContents.setWindowOpenHandler(({url})=>{if(!own(url))openOutside(url);return{action:'deny'}})
  remote.webContents.on('will-attach-webview',event=>event.preventDefault())
  const remoteSession=remote.webContents.session
  remoteSession.setPermissionRequestHandler((contents,permission,callback,details)=>callback(contents===remote.webContents&&own(contents.getURL())&&details.isMainFrame===true&&own(details.requestingUrl)&&(permission==='clipboard-sanitized-write'||permission==='media'&&(details.securityOrigin===verified.origin||details.securityOrigin===verified.origin+'/')&&details.mediaTypes?.length>0&&details.mediaTypes.every(type=>type==='audio'))))
  remoteSession.setPermissionCheckHandler((contents,permission,origin,details)=>Boolean(contents===remote.webContents&&own(contents.getURL())&&details.isMainFrame===true&&own(details.requestingUrl)&&(origin===verified.origin||origin===verified.origin+'/')&&(permission==='clipboard-sanitized-write'||permission==='media'&&(details.securityOrigin===verified.origin||details.securityOrigin===verified.origin+'/')&&details.mediaType==='audio')))
  remoteSession.on('will-download',(event,item,contents)=>{if(contents!==remote.webContents||!own(contents.getURL())||!(own(item.getURL())||item.getURL().startsWith(`blob:${verified.origin}/`))){event.preventDefault();return}item.setSaveDialogOptions({title:'保存远程工作区文件',defaultPath:path.join(app.getPath('downloads'),path.basename(item.getFilename()))})})
  let closing=false,closeFlushing=false
  remote.on('close',event=>{if(quitApproved||closing)return;event.preventDefault();if(quitting||closeFlushing)return;closeFlushing=true;void(async()=>{try{if(await settleRemoteDrafts(remote)){closing=true;remote.close()}}finally{closeFlushing=false}})()})
  remote.on('closed',()=>{remoteWindows.delete(verified.key);if(backend&&!quitting)void backend.fetch(`/api/remote-hosts/${encodeURIComponent(connection.profile_id)}/disconnect`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({generation:connection.generation}),signal:AbortSignal.timeout(5000)}).catch(()=>{})})
  await remote.loadURL(verified.url)
}
function navigate(url) {
  const target=window
  navigation=navigation.catch(()=>{}).then(()=>{if(target&&!target.isDestroyed()&&!quitting)return target.loadURL(url)})
  return navigation
}
let state={state:'starting',message:'正在启动工作台…'}
const settingsFile=path.join(userData,'desktop.json')
let settings=readSettings(settingsFile)
async function prepareEditorTarget(request){
  const query=new URLSearchParams({path:request.path,line:String(request.line||1),column:String(request.column||1),expected_root:request.expected_root||'',expected_project_fingerprint:request.expected_project_fingerprint||'',...(request.thread_id?{thread_id:request.thread_id}:{})})
  const remote=request.remote,route=remote?`/api/remote-hosts/${encodeURIComponent(remote.profile_id)}/editor-target`:`/api/runtime/projects/${encodeURIComponent(request.project_id)}/dev/editor-target?${query}`
  const response=await backend.fetch(route,{signal:AbortSignal.timeout(15000),...(remote?{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({...request,...remote})}:{})}),value=await response.json();if(!response.ok)throw Error(value.detail||'无法核对编辑器目标');return remote?{...value,host_config:value.ssh}:value
}
const externalEditors=new ExternalEditors({read:()=>settings.externalEditors,save:value=>{settings={...settings,externalEditors:value};saveSettings(settingsFile,settings)},prepare:prepareEditorTarget})
const threadWorkspaceTargets=new ThreadWorkspaceTargets({read:()=>settings.workspaceOpen,save:value=>{settings={...settings,workspaceOpen:value};saveSettings(settingsFile,settings)},prepare:prepareEditorTarget})
async function remoteEditorTargets(request){
  const remote=request.remote;if(!remote||!/^[-\w]{1,160}$/.test(remote.profile_id||''))throw Error('SSH主机配置无效')
  const response=await backend.fetch(`/api/remote-hosts/${encodeURIComponent(remote.profile_id)}/editor-targets`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({...remote,kind:request.kind,project_id:request.project_id,thread_id:request.thread_id||'',offset:request.offset||0}),signal:AbortSignal.timeout(15000)}),value=await response.json();if(!response.ok)throw Error(value.detail||'无法读取SSH编辑器目标');return value
}
const companion=new DesktopCompanion({BrowserWindow,screen,ipcMain,assets:path.join(app.getAppPath(),'assets'),dispatch:command=>{if(command==='show')showWindow();else dispatchCommand(command)},onPreferencesChanged:value=>{settings={...settings,companion:value};saveSettings(settingsFile,settings);for(const target of [window,...chatWindows.keys()])if(target&&!target.isDestroyed())target.webContents.send('desktop:companion-changed',companion.info())}})
const shortcuts=new DesktopShortcuts(globalShortcut,dispatchCommand)
const data=cli.data || settings.data || path.join(userData,'backend')
const workspace=cli.workspace || settings.workspace || path.join(app.getPath('documents'),'NEXUS')
const paths=runtimePaths(app.getAppPath(),process.resourcesPath,app.isPackaged)
let build=app.isPackaged?{verification:'pending'}:{verification:'development'}
let configuredUpdateFeed,updateConfigurationError
try{configuredUpdateFeed=updateFeed(process.env.WORKBENCH_UPDATE_FEED||settings.updateFeed)}catch(error){updateConfigurationError=error.message}
const updates=new DesktopUpdates(autoUpdater,{available:false,feed:configuredUpdateFeed,onInstall:()=>{installUpdate=true;app.quit()}})
if(updateConfigurationError)updates.state={phase:'error',message:updateConfigurationError}
function publish(next) {state=next;if(window&&!window.isDestroyed())window.webContents.send('desktop:status',state)}
function validateSender(event) {
  const target=localWindow(event.sender)
  if(!target||event.senderFrame!==target.webContents.mainFrame||!trustedPage(event.senderFrame.url))throw Error('Unauthorized desktop IPC')
  return target
}
function showWindow() {if(window){window.show();window.focus()}}
function openThread(id){if(!/^[A-Za-z0-9_-]{1,160}$/.test(id))return;state.initialThread=id;showWindow();if(window&&!window.isDestroyed())window.webContents.send('desktop:open-thread',id)}
const attention=new DesktopNotifications({fetchItems:async()=>{if(state.state!=='ready')return[];const r=await backend.fetch('/api/runtime/attention',{signal:AbortSignal.timeout(5000)});if(!r.ok)throw Error('通知读取失败');const items=(await r.json()).items;if(companion.info().mode!=='off'){const response=await backend.fetch('/api/threads',{signal:AbortSignal.timeout(5000)});if(response.ok){const threads=(await response.json()).threads||[],waiting=new Set(items.filter(item=>item.kind==='approval'||item.kind==='question').map(item=>item.thread_id));for(const thread of threads)if(thread.active_run?.status==='waiting')waiting.add(thread.id);companion.update({running:threads.filter(thread=>thread.active_run?.status==='running'&&!waiting.has(thread.id)).length,waiting:waiting.size,failed:items.filter(item=>item.kind==='completion'&&item.id.endsWith(':failed')).length})}}return items},foreground:()=>Boolean(window?.isFocused()),preferences:()=>notificationPreferences(settings.notifications),open:openThread,show:({title,body,click})=>{if(Notification.isSupported()){const n=new Notification({title,body});n.on('click',click);n.show()}}})
let attentionPushPending=false
function triggerAttentionPoll(){
  if(state.state!=='ready'||attentionPushPending)return
  attentionPushPending=true
  void attention.poll().catch(()=>{}).finally(()=>{attentionPushPending=false})
}
const eventsStream=new DesktopEventsStream({
  fetchStream:(route,init)=>backend.fetch(route,init),
  onEvent:event=>{
    if(event.kind==='attention_changed'||event.kind==='runs_changed'||event.kind==='threads_changed'||event.kind==='resync_required'){
      triggerAttentionPoll()
    }
  },
})
const attentionTimer=setInterval(()=>{if(state.state==='ready'&&!eventsStream.connected)triggerAttentionPoll()},30000);attentionTimer.unref()
app.on('open-url',(event,url)=>{event.preventDefault();const id=parseDeepLink(url);if(id)openThread(id)})
function saveWindow() {
  if(window&&!window.isDestroyed())settings={...settings,bounds:window.getNormalBounds(),maximized:window.isMaximized()}
  saveSettings(settingsFile,settings)
}
async function boot() {
  if(quitting)return
  if(booting)return booting
  booting=(async()=>{
    const bootStarted=Date.now()
    publish({state:'starting',message:'正在启动工作台…'})
    eventsStream.stop()
    await backend?.stop()
    try {
      if(app.isPackaged&&build.verification!=='verified'){
        publish({state:'starting',message:'正在校验安装包完整性…'})
        const verifyStarted=Date.now()
        build=await readBuildIdentityAsync(path.dirname(paths.binary),path.join(process.resourcesPath,'app.asar'),app.isPackaged)
        updates.available=app.isPackaged&&build.signing?.kind==='developer-id'
        if(build.verification!=='verified')throw Error(`安装构建校验失败（${build.reason}），请重新安装已验证的完整安装包。`)
        console.info(`Desktop build verified in ${Date.now()-verifyStarted}ms`)
      }
      if(!cli.workspace && !settings.workspace)await fs.promises.mkdir(workspace,{recursive:true})
      const verifiedBuild=build.verification==='verified'?build.compilation?.build:undefined
      backend=new BackendHost({...paths,data,workspace,node:process.execPath,verifiedBuild,logFile:path.join(userData,'logs/backend.log')})
      backend.on('offline',message=>{if(!quitting){publish({state:'offline',message});if(!booting&&window&&!window.isDestroyed())void navigate('app://workbench/desktop/startup.html').catch(()=>{})}})
      backend.on('tcc-wait',message=>{if(!quitting&&state.state==='starting')publish({state:'starting',waitingPermission:true,message})})
      backend.on('stage',({stage})=>{if(!quitting&&state.state==='starting'&&state.waitingPermission&&!['spawn','lock','data','workspace'].includes(stage))publish({state:'starting',message:'正在初始化工作台服务…'})})
      publish({state:'starting',message:'正在启动本地引擎…'})
      await backend.start()
      settings={...settings,data,workspace};saveSettings(settingsFile,settings)
      if(!settings.initialized && !cli.thread) {
        const response=await backend.fetch('/api/threads');const {threads}=await response.json()
        state.initialThread=threads?.find(thread=>!thread.archived)?.id
      }
      if(!companionRestored){const savedCompanion=settings.companion;companionRestored=true;if(savedCompanion?.mode&&savedCompanion.mode!=='off')try{companion.set(savedCompanion)}catch(error){console.error('Companion configuration:',error.message)}}
      publish({state:'ready',message:'',initialThread:cli.thread || state.initialThread})
      eventsStream.start()
      triggerAttentionPoll()
      if(!quitting&&window&&!window.isDestroyed())await navigate(APP_URL)
      settings.initialized=true;saveSettings(settingsFile,settings)
      backend.appendLog(`[desktop-ready] totalMs=${Date.now()-bootStarted}\n`)
    } catch(error) {
      console.error('Desktop startup failed:',error.message)
      await backend?.stop()
      publish({state:'offline',message:error.message})
      if(!quitting&&window&&!window.isDestroyed())await navigate('app://workbench/desktop/startup.html')
    }
  })().finally(()=>{booting=undefined})
  return booting
}
function makeWindow() {
  if(window&&!window.isDestroyed()){showWindow();return}
  const bounds=settings.bounds
  const valid=bounds&&[bounds.x,bounds.y,bounds.width,bounds.height].every(Number.isFinite)&&screen.getAllDisplays().some(display=>bounds.x<display.workArea.x+display.workArea.width&&bounds.y<display.workArea.y+display.workArea.height&&bounds.x+bounds.width>display.workArea.x&&bounds.y+bounds.height>display.workArea.y)
  window=new BrowserWindow({...(valid?bounds:{width:1440,height:1000}),minWidth:900,minHeight:620,show:false,title:'NEXUS · 星枢',backgroundColor:'#1e1e1e',...(process.platform==='darwin'?{titleBarStyle:'hiddenInset',trafficLightPosition:{x:16,y:15},acceptFirstMouse:true}:{}),webPreferences:{preload:path.join(__dirname,'preload.cjs'),nodeIntegration:false,contextIsolation:true,sandbox:true,webSecurity:true,webviewTag:false}})
  window.on('focus',()=>{lastLocalWindow=window})
  const contents=window.webContents
  // Original primary window: A9(44, zoom), not the separate HUD geometry.
  const positionWindowButtons=()=>{if(process.platform==='darwin'&&window&&!window.isDestroyed())window.setWindowButtonPosition({x:16,y:Math.round((44*window.webContents.getZoomFactor()-14)/2)})}
  window.webContents.on('zoom-changed',()=>setImmediate(positionWindowButtons))
  window.webContents.on('did-finish-load',positionWindowButtons)
  window.once('ready-to-show',()=>showWindow())
  if(settings.maximized)window.maximize()
  window.webContents.on('will-navigate',(event,url)=>{if(!trustedPage(url)){event.preventDefault();const external=externalUrl(url);if(external)void shell.openExternal(external)}})
  window.webContents.setWindowOpenHandler(({url})=>{const external=externalUrl(url);if(external)void shell.openExternal(external);return {action:'deny'}})
  window.webContents.on('will-attach-webview',event=>event.preventDefault())
  window.webContents.on('render-process-gone',(_event,details)=>{console.error('Desktop renderer stopped:',details.reason,details.exitCode);if(!quitting){publish({state:'offline',message:'界面进程已停止，请重新打开工作台。'});void navigate('app://workbench/desktop/startup.html').catch(()=>{})}})
  window.on('close',event=>{saveWindow();if(quitting&&!quitApproved){event.preventDefault();return}if(process.platform==='darwin'&&!quitting){event.preventDefault();window.hide()}})
  window.on('closed',()=>{mcpDevices.clear(contents);void voiceOwners.clear(contents);window=undefined})
  void navigate('app://workbench/desktop/startup.html').catch(()=>{})
}

if(!app.requestSingleInstanceLock())app.quit()
else {
  app.on('second-instance',(_event,args)=>{const target=args.map(parseDeepLink).find(Boolean);target?openThread(target):showWindow()})
  app.on('activate',()=>{if(!uiReady)return;if(!window)makeWindow();showWindow()})
  app.on('window-all-closed',()=>{if(process.platform!=='darwin')app.quit()})
  app.on('before-quit',event=>{
    if(quitting)return
    event.preventDefault();quitting=true
    saveWindow()
    void (async()=>{
      for(const remote of remoteWindows.values()){if(!await settleRemoteDrafts(remote)){quitting=false;remote.show();return}}
      for(const chat of chatWindows.keys()){if(!await flushRemote(chat)){quitting=false;chat.show();await dialog.showMessageBox(chat,{message:'聊天草稿尚未保存，已保留所有窗口。'});return}}
      if(state.state==='ready'&&window&&!window.isDestroyed()) {
        const nonce=require('node:crypto').randomUUID()
        const ok=await new Promise(resolve=>{const timer=setTimeout(()=>{draftFlush=undefined;resolve(false)},5000);draftFlush={nonce,resolve:ok=>{clearTimeout(timer);draftFlush=undefined;resolve(ok)}};window.webContents.send('desktop:flush-drafts',nonce)})
        if(!ok){quitting=false;showWindow();await dialog.showMessageBox(window,{message:'草稿尚未保存，已保留当前窗口。',detail:'请检查连接或草稿冲突，保存后再次退出。'});return}
      }
      eventsStream.stop();shortcuts.clear();await threadMenus.destroy();companion.destroy();await backend?.stop();await booting;session.defaultSession.flushStorageData();quitApproved=true;if(installUpdate)autoUpdater.quitAndInstall();else app.exit(0)
    })()
  })
  app.whenReady().then(async()=>{
    session.defaultSession.setPermissionRequestHandler((contents,permission,callback,details)=>{if(Boolean(localWindow(contents))&&trustedPage(contents.getURL())&&details.isMainFrame===true&&trustedPage(details.requestingUrl)){callback(permission==='clipboard-sanitized-write'||permission==='fullscreen'||permission==='media'&&(details.securityOrigin==='app://workbench'||details.securityOrigin==='app://workbench/')&&details.mediaTypes?.length>0&&details.mediaTypes.every(type=>type==='audio'));return}if(localWindow(contents)&&trustedPage(contents.getURL()))void mcpDevices.allow(contents,permission,details).then(callback,()=>callback(false));else callback(false)})
    session.defaultSession.setPermissionCheckHandler((contents,permission,origin,details)=>Boolean(localWindow(contents)&&contents&&trustedPage(contents.getURL())&&details.isMainFrame===true&&trustedPage(details.requestingUrl)&&(origin==='app://workbench'||origin==='app://workbench/')&&(permission==='clipboard-sanitized-write'||permission==='fullscreen'||permission==='media'&&(details.securityOrigin==='app://workbench'||details.securityOrigin==='app://workbench/')&&details.mediaType==='audio')))
    session.defaultSession.on('will-download',(event,item,contents)=>{if(!trustedDownload(item.getURL(),contents,localWindow(contents)?.webContents)){event.preventDefault();return}item.setSaveDialogOptions({title:'保存工作台文件',defaultPath:path.join(app.getPath('downloads'),path.basename(item.getFilename()))})})
    if(app.isPackaged)app.setAsDefaultProtocolClient('nexus')
    protocol.handle('app',createProtocol({...paths,assets:path.join(app.getAppPath(),'assets'),getBackend:()=>backend}))
    ipcMain.on('desktop:drafts-flushed',(event,value)=>{validateSender(event);if(draftFlush&&value?.nonce===draftFlush.nonce)draftFlush.resolve(value.ok===true)})
    ipcMain.handle('desktop:info',event=>{const target=validateSender(event),meta=chatWindows.get(target);return {...state,...(meta?{initialThread:meta.threadId,windowMode:meta.mode}:{windowMode:'main'}),version:app.getVersion(),platform:process.platform,dataDir:data,build}})
    ipcMain.handle('desktop:editors',(event,request)=>{validateSender(event);if(!request||request.action==='get')return externalEditors.configuration();if(request.action==='remote-targets')return remoteEditorTargets(request);if(request.action==='save')return externalEditors.configure(request);if(request.action==='prefer')return externalEditors.prefer(request);if(request.action==='open')return externalEditors.open(request);if(request.action==='inspect')return externalEditors.inspect(request.operation_id);if(request.action==='resolve')return externalEditors.resolve(request);if(request.action==='clear-history')return externalEditors.clear(request);throw Error('编辑器操作无效')})
    ipcMain.handle('desktop:shortcuts',(event,value)=>{validateSender(event);if(value!==undefined){const next=shortcutPreferences(value);const result=shortcuts.apply(next);settings={...settings,shortcuts:next};saveSettings(settingsFile,settings);for(const chat of [window,...chatWindows.keys()])if(chat&&!chat.isDestroyed())chat.webContents.send('desktop:shortcuts-changed',result);return result}return shortcuts.info()})
    ipcMain.handle('desktop:open-thread-workspace',(event,request)=>{validateSender(event);return threadWorkspaceTargets.open(request)})
    ipcMain.handle('desktop:thread-workspace-operation',(event,request)=>{validateSender(event);return threadWorkspaceTargets.operation(request)})
    ipcMain.handle('desktop:thread-menu',(event,request)=>threadMenus.show(validateSender(event),request))
    ipcMain.handle('desktop:cancel-thread-menu',event=>threadMenus.cancelFor(validateSender(event)))
    ipcMain.handle('desktop:open-chat-window',(event,request)=>{validateSender(event);return openChatWindow(request)})
    ipcMain.handle('desktop:window-state',(event,request)=>{const target=validateSender(event);if(request?.alwaysOnTop!==undefined){if(typeof request.alwaysOnTop!=='boolean')throw Error('置顶选项无效');target.setAlwaysOnTop(request.alwaysOnTop)}return{alwaysOnTop:target.isAlwaysOnTop(),mode:chatWindows.get(target)?.mode||'main'}})
    ipcMain.handle('desktop:show-window',event=>{const target=validateSender(event);target.show();target.focus()})
    ipcMain.handle('desktop:mcp-device-register',(event,value)=>{validateSender(event);return mcpDevices.register(event.sender,value)})
    ipcMain.handle('desktop:mcp-device-unregister',(event,value)=>{validateSender(event);mcpDevices.unregister(event.sender,value)})
    ipcMain.handle('desktop:voice-owner',(event,value)=>{validateSender(event);if(value?.action==='register')return voiceOwners.register(event.sender,value);if(value?.action==='unregister'){voiceOwners.unregister(event.sender,value);return}if(value?.action==='stop'&&typeof value.instance_id==='string')return voiceOwners.stop(value.instance_id);throw Error('语音窗口操作无效')})
    ipcMain.handle('desktop:companion',(event,value)=>{validateSender(event);return value===undefined?companion.info():companion.set(value)})
    ipcMain.handle('desktop:notifications',(event,value)=>{validateSender(event);if(value!==undefined){settings={...settings,notifications:notificationPreferences(value)};saveSettings(settingsFile,settings)}return notificationPreferences(settings.notifications)})
    ipcMain.handle('desktop:updates',(event,request)=>{validateSender(event);if(request?.action==='configure'){const feed=updateFeed(request.feed);settings={...settings,updateFeed:feed};saveSettings(settingsFile,settings);updates.feed=feed;return updates.info()}if(request?.action==='check')return updates.check();if(request?.action==='install')return updates.install();return updates.info()})
    ipcMain.handle('desktop:open-remote',(event,connection)=>{validateSender(event);return openRemoteWindow(connection)})
    ipcMain.handle('desktop:pick-directory',async(event,intent)=>{validateSender(event);return require('./data-access.cjs').pickDirectory(dialog,window,data,intent)})
    ipcMain.handle('desktop:retry',async event=>{validateSender(event);if(booting&&state.waitingPermission){await backend?.stop();await booting.catch(()=>{})}return boot()})
    const menu=[
      ...(process.platform==='darwin'?[{label:app.name,submenu:[{label:'关于 NEXUS 工作台',click:()=>dialog.showMessageBox(window,{message:'NEXUS · 星枢',detail:`桌面客户端 ${app.getVersion()}\nElectron ${process.versions.electron}\n内嵌 Codex Rust 内核\n构建校验：${build.verification}${build.buildId?`\n构建：${build.buildId}\n源码：${build.source.revision}${build.source.dirty?'（含未提交修改）':''}\n构建时间：${build.builtAt}`:''}${build.reference?`\n参考 Codex：${build.reference.version}`:''}`})},{type:'separator'},{role:'hide'},{role:'hideOthers'},{role:'unhide'},{type:'separator'},{role:'quit'}]}]:[]),
      {label:'文件',submenu:[{label:'打开项目…',accelerator:'CmdOrCtrl+O',click:()=>{showWindow();window?.webContents.send('desktop:open-project')}},{label:'快捷聊天',click:()=>dispatchCommand('quick-chat')},{label:'在新窗口打开聊天',click:()=>{void openChatWindow()}},{label:'显示工作台',click:showWindow},{label:'打开数据目录',click:()=>shell.openPath(data)},{type:'separator'},...(process.platform==='darwin'?[]:[{role:'quit'}])]},
      {label:'编辑',submenu:[{role:'undo'},{role:'redo'},{type:'separator'},{role:'cut'},{role:'copy'},{role:'paste'},{role:'selectAll'}]},
      {label:'视图',submenu:[{role:'reload'},{role:'resetZoom'},{role:'zoomIn'},{role:'zoomOut'},{role:'togglefullscreen'},{label:'重启后端',click:()=>{void boot()}}]},
      {label:'窗口',submenu:[{role:'minimize'},{role:'zoom'},{label:'显示工作台',click:showWindow}]},
    ]
    Menu.setApplicationMenu(Menu.buildFromTemplate(menu))
    try{shortcuts.apply(settings.shortcuts)}catch(error){console.error('Global shortcut registration:',error.message)}
    uiReady=true;makeWindow();await boot()
  }).catch(error=>{dialog.showErrorBox('工作台启动失败',error.message);app.quit()})
}
