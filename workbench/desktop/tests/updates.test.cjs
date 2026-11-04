const {test}=require('node:test'),assert=require('node:assert/strict'),{EventEmitter}=require('node:events')
const {DesktopUpdates,updateFeed}=require('../src/updates.cjs')
test('updater requires an explicit HTTPS feed and signed delivery',()=>{
 for(const url of ['http://example.com/feed','https://user:key@example.com/feed','file:///feed'])assert.throws(()=>updateFeed(url))
 const native=new EventEmitter();let checks=0,installed=0;native.setFeedURL=v=>{assert.equal(v.url,'https://updates.example/feed');assert.equal(v.serverType,'json')};native.checkForUpdates=()=>{checks++}
 const unavailable=new DesktopUpdates(native,{available:false,feed:'https://updates.example/feed',onInstall:()=>installed++});assert.throws(()=>unavailable.check());assert.equal(checks,0)
 const updater=new DesktopUpdates(native,{available:true,feed:'https://updates.example/feed',onInstall:()=>installed++})
 assert.throws(()=>updater.install());updater.check();updater.check();assert.equal(checks,1)
 native.emit('update-downloaded',{},'release notes','0.2.0',new Date());assert.equal(updater.info().phase,'ready');updater.install();assert.equal(installed,1)
 native.emit('error',Error('signature invalid'));assert.equal(updater.info().phase,'error');assert.throws(()=>updater.install())
})
