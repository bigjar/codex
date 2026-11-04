const test=require('node:test'),assert=require('node:assert/strict'),{EventEmitter}=require('node:events')
const {menuRequest,DesktopThreadMenu,iconNames}=require('../src/thread-menu.cjs')
function fixture(){
 const menus=[],images=[],Menu={buildFromTemplate(items){const menu={items,closed:false,popup(options){this.options=options},closePopup(owner){this.closed=owner;this.options.callback()}};menus.push(menu);return menu}},nativeImage={createFromBuffer(buffer){assert.equal(buffer.subarray(1,4).toString(),'PNG');const image={size:[buffer.readUInt32BE(16),buffer.readUInt32BE(20)],representations:[],addRepresentation(r){this.representations.push(r)},setTemplateImage(value){this.template=value}};images.push(image);return image}}
 const owner=()=>{const window=new EventEmitter();window.destroyed=false;window.isDestroyed=()=>window.destroyed;window.getContentBounds=()=>({width:320,height:240});window.webContents=new EventEmitter();window.webContents.isDestroyed=()=>window.destroyed;return window}
 return{menus,images,owner,controller:new DesktopThreadMenu({Menu,nativeImage,platform:'darwin'})}
}
const action={id:'rename-thread',label:'重命名',icon:'pencil',accelerator:'alt+cmdorctrl+r'}
test('thread native menu accepts bounded nested declarative items and canonical accelerators',()=>{
 assert.deepEqual(menuRequest({items:[action,{type:'separator'},{id:'projects',label:'项目',icon:'folder',submenu:[{id:'project:1',label:'工程一',checked:true}]}],x:12,y:23}),{items:[{id:'rename-thread',label:'重命名',icon:'pencil',type:'normal',enabled:true,accelerator:'CommandOrControl+Alt+R'},{type:'separator'},{id:'projects',label:'项目',icon:'folder',type:'normal',enabled:true,submenu:[{id:'project:1',label:'工程一',checked:true,type:'checkbox',enabled:true}]}],x:12,y:23})
 for(const name of ['pencil','pin','unpin','eye','folder','list','branch','copy','window','open','archive','trash','check','new'])assert.ok(iconNames.includes(name))
})
test('thread menu rejects unknown executable fields, misleading labels, duplicate IDs and bounded amplification',()=>{
 for(const value of [{items:[{...action,click:'execute'}]},{items:[{...action,role:'quit'}]},{items:[{...action,icon:'file:///private'}]},{items:[{...action,label:'bad\nlabel'}]},{items:[{...action,label:'a'.repeat(161)}]},{items:[{...action,label:'a\u202eb'}]},{items:[{...action,id:'bad\nidentifier'}]},{items:[action,{id:'nested',label:'nested',submenu:[action]}]},{items:[{type:'separator',label:'bad'}]},{items:[action],x:0},{items:[action],x:-1,y:1},{items:[action],x:1.2,y:1},{items:[action],x:32768,y:1},{items:[{...action,accelerator:'Command+Q+W'}]},{items:[{...action,checked:'true'}]},{items:[{...action,type:'normal',checked:true}]},{items:[{id:'nested',label:'nested',submenu:[],accelerator:'Command+W'}]},{items:[],role:'quit'}])assert.throws(()=>menuRequest(value))
 let deep=[action];for(let i=0;i<4;i++)deep=[{id:'level:'+i,label:'level',submenu:deep}];assert.throws(()=>menuRequest({items:deep}),/层级/)
 assert.throws(()=>menuRequest({items:Array.from({length:8},(_,i)=>({id:'group:'+i,label:'group',submenu:Array.from({length:40},(_,j)=>({id:i+':'+j,label:'item'}))}))}),/项目无效/)
})
test('native menu returns enabled leaf ID only after native close and clamps popup to owning content',async()=>{
 const f=fixture(),owner=f.owner(),pending=f.controller.show(owner,{items:[action,{id:'blocked',label:'disabled',enabled:false}],x:500,y:300}),menu=f.menus[0];let settled=false;pending.then(()=>{settled=true})
 assert.equal(menu.options.window,owner);assert.equal(menu.options.x,319);assert.equal(menu.options.y,239);assert.equal(menu.items[0].registerAccelerator,false)
 menu.items[1].click();menu.items[0].click();await Promise.resolve();assert.equal(settled,false);menu.options.callback();assert.equal(await pending,'rename-thread');assert.equal(f.controller.active,null);assert.equal(owner.listenerCount('closed'),0);assert.equal(owner.webContents.listenerCount('did-start-navigation'),0)
 assert.equal(f.images[0].template,true);assert.deepEqual(f.images[0].size,[16,16]);assert.equal(f.images[0].representations[0].scaleFactor,2);assert.equal(f.images[0].representations[0].buffer.readUInt32BE(16),32)
})
test('new request cancels old popup, old callbacks cannot dispatch, and sender cancellation cannot affect another window',async()=>{
 const f=fixture(),a=f.owner(),b=f.owner(),first=f.controller.show(a,{items:[action]}),old=f.menus[0],second=f.controller.show(b,{items:[{id:'copy',label:'复制',icon:'copy'}]})
 await Promise.resolve();await Promise.resolve();const current=f.menus[1]
 assert.equal(await first,null);assert.equal(old.closed,a);old.items[0].click();old.options.callback();f.controller.cancelFor(a);assert.equal(f.controller.active.owner,b);current.items[0].click();current.options.callback();assert.equal(await second,'copy')
 const third=f.controller.show(a,{items:[action]});f.controller.cancelFor(a);assert.equal(await third,null);assert.equal(f.controller.active,null)
})
test('main navigation, window destruction and application teardown close owned menu and clear listeners',async()=>{
 const f=fixture(),owner=f.owner(),first=f.controller.show(owner,{items:[action]});owner.webContents.emit('did-start-navigation',{},'https://nested.invalid',false,false);assert.equal(f.controller.active.owner,owner);owner.webContents.emit('did-start-navigation',{},'app://workbench/index.html',false,true);assert.equal(await first,null)
 const second=f.controller.show(owner,{items:[action]});owner.destroyed=true;owner.webContents.emit('destroyed');assert.equal(await second,null);assert.equal(owner.listenerCount('closed'),0)
 const other=f.owner(),last=f.controller.show(other,{items:[action]});await f.controller.destroy();assert.equal(await last,null);assert.equal(f.controller.icons.size,0)
})
test('native popup errors reject instead of pretending cancellation; dead window cannot open menu',async()=>{
 const f=fixture(),owner=f.owner();f.controller.Menu={buildFromTemplate(){throw Error('native failure')}};await assert.rejects(f.controller.show(owner,{items:[action]}),/native failure/);assert.equal(f.controller.active,null)
 owner.destroyed=true;assert.throws(()=>f.controller.show(owner,{items:[action]}),/不可用/)
})
test('replacement waits for actual native close; a cancelled pending owner never reopens',async()=>{
 const f=fixture(),a=f.owner(),b=f.owner(),first=f.controller.show(a,{items:[action]}),old=f.menus[0];old.closePopup=()=>{}
 const second=f.controller.show(b,{items:[{id:'copy',label:'复制'}]});await Promise.resolve();assert.equal(f.menus.length,1);await f.controller.cancelFor(b);old.options.callback();assert.equal(await first,null);assert.equal(await second,null);assert.equal(f.menus.length,1)
})
test('missing native close rejects pending action and replacement; stale late click cannot dispatch',async()=>{
 const f=fixture(),a=f.owner(),b=f.owner();f.controller.closeTimeoutMs=5
 const first=f.controller.show(a,{items:[action]}),observed=assert.rejects(first,/尚未关闭/),old=f.menus[0];old.closePopup=()=>{}
 await assert.rejects(f.controller.show(b,{items:[{id:'copy',label:'复制'}]}),/尚未关闭/);await observed;assert.equal(f.controller.active,null);assert.equal(f.menus.length,1);old.items[0].click();old.options.callback();assert.equal(f.controller.active,null)
})
test('native popup converts CSS anchors with page zoom before rounding and DIP bounds clamping',async()=>{
 const f=fixture(),owner=f.owner();owner.webContents.getZoomFactor=()=>1.25
 const first=f.controller.show(owner,{items:[{id:'copy',label:'复制',submenu:[action]}],x:81,y:65}),menu=f.menus[0]
 assert.equal(menu.options.x,101);assert.equal(menu.options.y,81);assert.equal(menu.items[0].registerAccelerator,false);assert.equal(menu.items[0].submenu[0].registerAccelerator,false);menu.options.callback();assert.equal(await first,null)
 const second=f.controller.show(owner,{items:[action],x:300,y:230}),clamped=f.menus[1];assert.equal(clamped.options.x,319);assert.equal(clamped.options.y,239);clamped.options.callback();assert.equal(await second,null)
})
test('unavailable or invalid native zoom falls back to unscaled CSS anchors',async()=>{
 for(const zoom of [undefined,0,-1,NaN,Infinity,'1.25']){
  const f=fixture(),owner=f.owner();owner.webContents.getZoomFactor=()=>zoom;const pending=f.controller.show(owner,{items:[action],x:81,y:65}),menu=f.menus[0];assert.equal(menu.options.x,81);assert.equal(menu.options.y,65);menu.options.callback();await pending
 }
 const f=fixture(),owner=f.owner();owner.webContents.getZoomFactor=()=>{throw Error('window zoom unavailable')};const pending=f.controller.show(owner,{items:[action],x:81,y:65}),menu=f.menus[0];assert.equal(menu.options.x,81);assert.equal(menu.options.y,65);menu.options.callback();await pending
})
