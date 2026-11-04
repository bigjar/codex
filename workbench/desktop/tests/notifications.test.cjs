const {test}=require('node:test'),assert=require('node:assert/strict')
const {DesktopNotifications,notificationPreferences}=require('../src/notifications.cjs')
const {parseDeepLink,trustedDownload}=require('../src/config.cjs')
test('deep links and downloads stay inside the trusted desktop origin',()=>{
 assert.equal(parseDeepLink('nexus://threads/thread_1'),'thread_1')
 for(const v of ['https://threads/a','nexus://user:pass@threads/a','nexus://threads/a?x=b','nexus://threads/../x','nexus://threads/a/b'])assert.equal(parseDeepLink(v),undefined)
 const page={getURL:()=> 'app://workbench/index.html'}
 assert.equal(trustedDownload('blob:app://workbench/uuid',page,page),true)
 assert.equal(trustedDownload('https://external/download',page,page),false)
 assert.equal(trustedDownload('blob:app://workbench/uuid',{getURL:page.getURL},page),false)
})
test('notifications seed existing work, deduplicate and honor focus/category settings',async()=>{
 let items=[{id:'old',thread_id:'t',kind:'completion'}],foreground=false,prefs=notificationPreferences({}),shown=[],opened=[]
 const n=new DesktopNotifications({fetchItems:async()=>items,foreground:()=>foreground,preferences:()=>prefs,show:v=>shown.push(v),open:id=>opened.push(id)})
 await n.poll();assert.equal(shown.length,0)
 items.push({id:'new',thread_id:'t',kind:'question',body:'needs input'});await n.poll();assert.equal(shown.length,1);shown[0].click();assert.deepEqual(opened,['t'])
 await n.poll();assert.equal(shown.length,1)
 foreground=true;items.push({id:'foreground',thread_id:'t',kind:'completion'});await n.poll();assert.equal(shown.length,1)
 foreground=false;prefs={mode:'always',approvals:false,questions:true};items.push({id:'approval',thread_id:'t',kind:'approval'});await n.poll();assert.equal(shown.length,1)
 prefs.mode='never';items.push({id:'muted',thread_id:'t',kind:'completion'});await n.poll();assert.equal(shown.length,1)
})
