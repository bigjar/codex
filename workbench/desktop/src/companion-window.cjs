// Native, opt-in attention companion. No Workbench origin, credentials or chat data.
const path=require('node:path')
const {pathToFileURL}=require('node:url')
const {randomUUID}=require('node:crypto')
const CHANNEL='desktop:companion-action',STATE='desktop:companion-state'
const MODES=new Set(['off','mini','cat']),COMMANDS=new Set(['show','quick-chat','voice','hide'])
function counts(value={}){return Object.fromEntries(['running','waiting','failed'].map(key=>[key,Math.max(0,Math.min(999,Math.floor(Number(value[key])||0)))]))}
function boundedPosition(position,displays,width=180,height=180){
 const areas=displays.map(display=>display.workArea).filter(Boolean)
 const p={x:Number(position?.x),y:Number(position?.y)},area=areas.find(a=>Number.isFinite(p.x)&&Number.isFinite(p.y)&&p.x>=a.x-width+40&&p.x<=a.x+a.width-40&&p.y>=a.y&&p.y<=a.y+a.height-40)||areas[0]||{x:0,y:0,width:1024,height:768}
 return {x:Math.round(Math.max(area.x,Math.min(Number.isFinite(p.x)?p.x:area.x+area.width-width-24,area.x+Math.max(0,area.width-width)))),y:Math.round(Math.max(area.y,Math.min(Number.isFinite(p.y)?p.y:area.y+area.height-height-24,area.y+Math.max(0,area.height-height))))}
}
class DesktopCompanion{
 constructor({BrowserWindow,screen,ipcMain,assets,dispatch,onPreferencesChanged=()=>{}}){Object.assign(this,{BrowserWindow,screen,ipcMain,assets,dispatch,onPreferencesChanged});this.window=null;this.mode='off';this.position=undefined;this.status=counts();this.page=pathToFileURL(path.join(assets,'companion.html')).href;ipcMain.handle(CHANNEL,(event,value)=>this.action(event,value))}
 info(){return {mode:this.mode,position:this.position,...this.status}}
 trusted(event){const c=this.window?.webContents;return !!c&&!c.isDestroyed()&&event.sender===c&&event.senderFrame===c.mainFrame&&event.senderFrame.url===this.page}
 action(event,value){
  if(!this.trusted(event))throw Error('伴侣窗口来源无效')
  if(!value||Object.keys(value).some(key=>key!=='command')||!COMMANDS.has(value.command))throw Error('伴侣命令无效')
  if(value.command==='hide')this.set({mode:'off'})
  else this.dispatch(value.command)
  return this.info()
 }
 set(value={}){
  if(!MODES.has(value.mode)||Object.keys(value).some(key=>!['mode','position'].includes(key)))throw Error('伴侣设置无效')
  this.mode=value.mode
  if(value.position)this.position=boundedPosition(value.position,this.screen.getAllDisplays())
  if(this.mode==='off'){const previous=this.window;this.window=null;if(previous&&!previous.isDestroyed())previous.destroy()}
  else if(!this.window||this.window.isDestroyed())this.create()
  else this.send()
  this.onPreferencesChanged({mode:this.mode,position:this.position})
  return this.info()
 }
 update(value){this.status=counts(value);this.send()}
 send(){if(this.window&&!this.window.isDestroyed())this.window.webContents.send(STATE,this.info())}
 create(){
  const position=boundedPosition(this.position,this.screen.getAllDisplays());this.position=position
  const win=new this.BrowserWindow({width:180,height:180,...position,frame:false,transparent:true,hasShadow:false,resizable:false,maximizable:false,minimizable:false,fullscreenable:false,skipTaskbar:true,alwaysOnTop:true,show:false,title:'NEXUS Mini',webPreferences:{partition:'companion-'+randomUUID(),preload:path.join(__dirname,'companion-preload.cjs'),nodeIntegration:false,contextIsolation:true,sandbox:true,webSecurity:true,webviewTag:false}})
  this.window=win
  win.setAlwaysOnTop(true,'floating')
  win.webContents.session.setPermissionRequestHandler((_contents,_permission,callback)=>callback(false));win.webContents.session.setPermissionCheckHandler(()=>false)
  win.webContents.session.webRequest.onBeforeRequest((details,callback)=>callback({cancel:!details.url.startsWith(pathToFileURL(this.assets+path.sep).href)}))
  win.webContents.session.on('will-download',event=>event.preventDefault())
  win.webContents.setWindowOpenHandler(()=>({action:'deny'}));win.webContents.on('will-navigate',event=>event.preventDefault());win.webContents.on('will-attach-webview',event=>event.preventDefault())
  win.webContents.on('did-finish-load',()=>{if(this.window!==win||win.isDestroyed())return;this.send();win.showInactive()})
  win.on('moved',()=>{if(win.isDestroyed()||this.window!==win)return;const [x,y]=win.getPosition();this.position=boundedPosition({x,y},this.screen.getAllDisplays());this.onPreferencesChanged({mode:this.mode,position:this.position})})
  win.on('closed',()=>{if(this.window===win){this.window=null;this.mode='off';this.onPreferencesChanged({mode:'off',position:this.position})}})
  void win.loadURL(this.page).catch(()=>{if(this.window===win)this.set({mode:'off'})})
 }
 destroy(){this.ipcMain.removeHandler(CHANNEL);const previous=this.window;this.window=null;if(previous&&!previous.isDestroyed())previous.destroy()}
}
module.exports={DesktopCompanion,counts,boundedPosition}
