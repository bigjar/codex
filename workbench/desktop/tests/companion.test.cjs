const {test}=require('node:test'),assert=require('node:assert/strict'),{EventEmitter}=require('node:events')
const {DesktopCompanion,counts,boundedPosition}=require('../src/companion-window.cjs')
const area={workArea:{x:10,y:20,width:900,height:700}}
function fixture(){
 const handlers=new Map(),seen=[],windows=[]
 class Window extends EventEmitter{
  constructor(options){super();this.options=options;windows.push(this);this.webContents=new EventEmitter();Object.assign(this.webContents,{mainFrame:{url:''},isDestroyed:()=>this.dead,send:(channel,value)=>seen.push({channel,value}),setWindowOpenHandler:fn=>this.popup=fn,session:{setPermissionRequestHandler:fn=>this.permission=fn,setPermissionCheckHandler:fn=>this.permissionCheck=fn,webRequest:{onBeforeRequest:fn=>this.request=fn},on:()=>{}}})}
  setAlwaysOnTop(...args){this.top=args}loadURL(url){this.url=url;this.webContents.mainFrame.url=url;return Promise.resolve()}isDestroyed(){return !!this.dead}destroy(){this.dead=true;this.emit('closed')}showInactive(){this.shown=true}getPosition(){return[25,35]}
 }
 const prefs=[],dispatch=[]
 const companion=new DesktopCompanion({BrowserWindow:Window,screen:{getAllDisplays:()=>[area]},ipcMain:{handle:(key,fn)=>handlers.set(key,fn),removeHandler:key=>handlers.delete(key)},assets:'/tmp/fixed-assets',dispatch:command=>dispatch.push(command),onPreferencesChanged:value=>prefs.push(value)})
 return {companion,handlers,windows,seen,prefs,dispatch}
}
test('native companion is opt-in, isolated and passes only bounded attention counts',()=>{
 const f=fixture();assert.equal(f.windows.length,0);f.companion.set({mode:'cat',position:{x:9999,y:-900}});const win=f.windows[0]
 assert.equal(win.options.transparent,true);assert.equal(win.options.frame,false);assert.equal(win.options.alwaysOnTop,true);assert.equal(win.options.webPreferences.nodeIntegration,false);assert.equal(win.options.webPreferences.contextIsolation,true);assert.equal(win.options.webPreferences.sandbox,true);assert.match(win.options.webPreferences.partition,/^companion-/);assert.deepEqual(win.top,[true,'floating'])
 win.webContents.emit('did-finish-load');assert.equal(win.shown,true)
 f.companion.update({running:3.9,waiting:99999,failed:-1,title:'private chat',api_key:'secret',thread_id:'not-allowed'});assert.deepEqual(f.seen.at(-1).value,{mode:'cat',position:{x:730,y:20},running:3,waiting:999,failed:0});assert.equal(JSON.stringify(f.seen).includes('secret'),false)
 let granted;win.permission(null,'media',v=>granted=v);assert.equal(granted,false);assert.equal(win.permissionCheck(),false);assert.deepEqual(win.popup({url:'https://example.test'}),{action:'deny'})
 let cancelled;win.request({url:'https://example.test'},v=>cancelled=v.cancel);assert.equal(cancelled,true);win.request({url:'file:///tmp/fixed-assets/companion.js'},v=>cancelled=v.cancel);assert.equal(cancelled,false)
 f.companion.destroy();assert.equal(win.dead,true);assert.equal(f.handlers.size,0)
})
test('companion command bridge rejects other windows, child frames and arbitrary commands',()=>{
 const f=fixture();f.companion.set({mode:'mini'});const win=f.windows[0],event={sender:win.webContents,senderFrame:win.webContents.mainFrame},handler=f.handlers.get('desktop:companion-action')
 assert.throws(()=>handler({...event,sender:{}},{command:'show'}),/来源/);assert.throws(()=>handler({...event,senderFrame:{url:win.url}},{command:'voice'}),/来源/);assert.throws(()=>handler(event,{command:'run_command'}),/命令/);assert.throws(()=>handler(event,{command:'show',text:'private'}),/命令/)
 handler(event,{command:'show'});handler(event,{command:'quick-chat'});handler(event,{command:'voice'});assert.deepEqual(f.dispatch,['show','quick-chat','voice']);handler(event,{command:'hide'});assert.equal(win.dead,true);assert.equal(f.companion.info().mode,'off');assert.throws(()=>handler(event,{command:'show'}),/来源/)
 f.companion.destroy()
})
test('companion validates modes and restores on-screen coordinates after display removal',()=>{
 assert.deepEqual(counts(),{running:0,waiting:0,failed:0});assert.deepEqual(boundedPosition({x:-5000,y:5000},[area]),{x:10,y:540});assert.deepEqual(boundedPosition(undefined,[area]),{x:706,y:516})
 const f=fixture();assert.throws(()=>f.companion.set({mode:'anything'}));assert.throws(()=>f.companion.set({mode:'mini',html:'arbitrary'}));f.companion.destroy()
})
