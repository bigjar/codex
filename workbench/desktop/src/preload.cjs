const {contextBridge,ipcRenderer}=require('electron')
const commands=[],commandListeners=new Set()
ipcRenderer.on('desktop:command',(_event,value)=>{if(commandListeners.size)for(const callback of commandListeners)callback(value);else{commands.push(value);if(commands.length>8)commands.shift()}})
function listen(channel,callback) {
  if(typeof callback!=='function')throw Error('callback required')
  const handler=(_event,value)=>callback(value)
  ipcRenderer.on(channel,handler)
  return()=>ipcRenderer.removeListener(channel,handler)
}
contextBridge.exposeInMainWorld('workbenchDesktop',Object.freeze({
  getInfo:()=>ipcRenderer.invoke('desktop:info'),
  editors:request=>ipcRenderer.invoke('desktop:editors',request),
  pickDirectory:intent=>ipcRenderer.invoke('desktop:pick-directory',intent),
  retryBackend:()=>ipcRenderer.invoke('desktop:retry'),
  onStatus:callback=>listen('desktop:status',callback),
  onBeforeQuit:callback=>listen('desktop:flush-drafts',async nonce=>{let ok=false;try{ok=await callback()===true}catch{}ipcRenderer.send('desktop:drafts-flushed',{nonce,ok})}),
  onOpenProject:callback=>listen('desktop:open-project',callback),
  onOpenThread:callback=>listen('desktop:open-thread',callback),
  notifications:value=>ipcRenderer.invoke('desktop:notifications',value),
  updates:request=>ipcRenderer.invoke('desktop:updates',request),
  openRemoteWindow:connection=>ipcRenderer.invoke('desktop:open-remote',connection),
  shortcuts:value=>ipcRenderer.invoke('desktop:shortcuts',value),
  onShortcutsChanged:callback=>listen('desktop:shortcuts-changed',callback),
  onCommand:callback=>{if(typeof callback!=='function')throw Error('callback required');commandListeners.add(callback);for(const command of commands.splice(0))queueMicrotask(()=>{if(commandListeners.has(callback))callback(command)});return()=>commandListeners.delete(callback)},
  openThreadWorkspace:request=>ipcRenderer.invoke('desktop:open-thread-workspace',request),
  threadWorkspaceOperation:request=>ipcRenderer.invoke('desktop:thread-workspace-operation',request),
  showThreadMenu:request=>ipcRenderer.invoke('desktop:thread-menu',request),
  cancelThreadMenu:()=>ipcRenderer.invoke('desktop:cancel-thread-menu'),
  openChatWindow:request=>ipcRenderer.invoke('desktop:open-chat-window',request),
  windowState:request=>ipcRenderer.invoke('desktop:window-state',request),
  showWindow:()=>ipcRenderer.invoke('desktop:show-window'),
  registerMcpDeviceView:value=>ipcRenderer.invoke('desktop:mcp-device-register',value),
  unregisterMcpDeviceView:value=>ipcRenderer.invoke('desktop:mcp-device-unregister',value),
  voiceLease:value=>ipcRenderer.invoke('desktop:voice-owner',value),
  onVoiceStop:callback=>listen('desktop:voice-stop',callback),
  companion:value=>ipcRenderer.invoke('desktop:companion',value),
  onCompanionChanged:callback=>listen('desktop:companion-changed',callback),
}))
