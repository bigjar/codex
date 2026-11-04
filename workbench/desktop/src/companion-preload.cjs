const {contextBridge,ipcRenderer}=require('electron')
contextBridge.exposeInMainWorld('nexusCompanion',Object.freeze({
 command:command=>ipcRenderer.invoke('desktop:companion-action',{command}),
 onState:callback=>{if(typeof callback!=='function')throw Error('callback required');const listener=(_event,value)=>callback(value);ipcRenderer.on('desktop:companion-state',listener);return()=>ipcRenderer.removeListener('desktop:companion-state',listener)},
}))
