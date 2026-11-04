import {test} from 'node:test'
import assert from 'node:assert/strict'
import {createServer} from 'node:http'
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import {chromium} from 'playwright'
import WebSocket from 'ws'
import vm from 'node:vm'
import {ExtensionBrowser} from '../dist/extension.js'

test('real MV3 extension: two-sided selected-tab authority, DOM/input/frame, revocation and owner preservation',{timeout:60000},async()=>{
 const temporary=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-extension-'))
 const token='extension-fixture-private-token-012345678901234567890'
 const fixture=createServer((request,response)=>{if(request.url==='/worker.js'){response.setHeader('content-type','application/javascript');response.end('postMessage("OWNER_WORKER_CONTINUES")');return}response.setHeader('content-type','text/html');response.end(`<title>Extension ${request.url}</title><h1>Extension selected tab</h1><label>Name<input></label><button>Example</button>`)})
 fixture.listen(0,'127.0.0.1');await once(fixture,'listening')
 const url=`http://127.0.0.1:${fixture.address().port}`
 let owner,service
 try{
  const extension=path.resolve('../web/public/browser-extension')
  owner=await chromium.launchPersistentContext(path.join(temporary,'owner'),{channel:'chromium',headless:true,args:[`--disable-extensions-except=${extension}`,`--load-extension=${extension}`]})
  const selected=await owner.newPage(),other=await owner.newPage();await selected.goto(url+'/selected');await other.goto(url+'/unrelated')
  let worker=owner.serviceWorkers()[0];if(!worker)worker=await owner.waitForEvent('serviceworker')
  const extensionId=new URL(worker.url()).hostname
  const popup=await owner.newPage();await popup.goto(`chrome-extension://${extensionId}/popup.html`)
  const tabId=await popup.evaluate(async url=>(await chrome.debugger.getTargets()).find(target=>target.url===url).tabId,url+'/selected')
  service=spawn(process.execPath,['dist/server.js'],{cwd:new URL('..',import.meta.url),stdio:['pipe','pipe','inherit'],env:{...process.env,WORKBENCH_BROWSER_TOKEN:token,WORKBENCH_BROWSER_DATA_DIR:path.join(temporary,'service'),WORKBENCH_BROWSER_HEADLESS:'1'}})
  const address=await new Promise((resolve,reject)=>{let output='';const timer=setTimeout(()=>reject(Error('browser service startup timeout')),10000);service.once('exit',code=>{clearTimeout(timer);reject(Error('early exit '+code))});service.stdout.on('data',chunk=>{output+=chunk;if(output.includes('\n')){clearTimeout(timer);resolve(JSON.parse(output.split('\n')[0]).address)}})})
  const post=async(route,body)=>(await fetch(address+route,{method:'POST',headers:{authorization:`Bearer ${token}`,'content-type':'application/json'},body:JSON.stringify(body)})).json()
  let n=0;const ext=(action,session='extension-chat')=>post('/external',{session,action,input_id:`extension-${n++}`})
  const pair=await ext('extension_pair');assert.equal(pair.ok,true,JSON.stringify(pair));assert.match(pair.result.pairing_url,/^ws:\/\/127\.0\.0\.1:\d+\/extension\/[a-f0-9]{64}$/)
  await new Promise(resolve=>{const denied=new WebSocket(pair.result.pairing_url,{origin:'https://untrusted.example'});denied.on('error',()=>{});denied.on('close',resolve);denied.on('open',()=>assert.fail('web origin must not claim the extension capability'))})
  assert.equal((await ext('extension_attach','foreign-chat')).ok,false)
  const shared=await popup.evaluate(async input=>chrome.runtime.sendMessage({type:'pair',...input}),{url:pair.result.pairing_url,tabId});assert.equal(shared.state,'selected',JSON.stringify(shared))
  for(let i=0;i<100;i++){if((await ext('extension_status')).result.state==='selected')break;await new Promise(resolve=>setTimeout(resolve,20))}
  assert.equal((await ext('extension_status')).result.tab.url,url+'/selected')
  const attached=await ext('extension_attach');assert.equal(attached.ok,true,JSON.stringify(attached));assert.equal(attached.result.external.endpoint,'browser-extension')
  const view=await post('/view',{session:'extension-chat'});assert.equal(view.ok,true,JSON.stringify(view));assert.equal(view.result.tabs.length,1);assert.equal(view.result.url,url+'/selected');assert.ok(view.result.image)
  const frozen=await post('/capture',{session:'extension-chat',view_id:view.result.view_id,frame_seq:view.result.frame_seq});assert.equal(frozen.result.image,view.result.image)
  await post('/control',{session:'extension-chat',action:'release'})
  const command=(tool,args={})=>post('/command',{session:'extension-chat',run:'extension-run',call:`extension-call-${n++}`,tool,args})
  const snapshot=await command('browser_snapshot');assert.equal(snapshot.ok,true,JSON.stringify(snapshot));const field=snapshot.result.elements.find(item=>item.tag==='input');assert.ok(field)
  assert.equal(await selected.evaluate(()=>new Promise((resolve,reject)=>{const worker=new Worker('/worker.js'),timer=setTimeout(()=>{worker.terminate();reject(Error('Sharing must not suspend owner workers'))},3000);worker.onmessage=event=>{clearTimeout(timer);worker.terminate();resolve(event.data)}})),'OWNER_WORKER_CONTINUES')
  const filled=await command('browser_fill',{revision:snapshot.result.revision,target:field.target,value:'EXPLICIT_SELECTED_TAB'});assert.equal(filled.ok,true,JSON.stringify(filled))
  assert.equal(await selected.locator('input').inputValue(),'EXPLICIT_SELECTED_TAB');assert.equal(await other.locator('input').inputValue(),'')
  assert.equal((await command('browser_tab_open',{url:url+'/forbidden'})).ok,false)
  assert.equal((await post('/profile',{session:'extension-chat',action:'clear',input_id:'no-profile-copy'})).ok,false)
  assert.equal((await command('browser_close')).ok,true)
  for(let i=0;i<100;i++){const state=await popup.evaluate(()=>chrome.runtime.sendMessage({type:'status'}));if(state.state==='disconnected')break;await new Promise(resolve=>setTimeout(resolve,20))}
  assert.equal((await popup.evaluate(()=>chrome.runtime.sendMessage({type:'status'}))).state,'disconnected')
  assert.equal(selected.isClosed(),false);assert.equal(other.isClosed(),false);assert.equal((await ext('extension_status')).result.state,'disconnected')
  const next=await ext('extension_pair');await popup.evaluate(input=>chrome.runtime.sendMessage({type:'pair',...input}),{url:next.result.pairing_url,tabId})
  for(let i=0;i<100;i++){if((await ext('extension_status')).result.state==='selected')break;await new Promise(resolve=>setTimeout(resolve,20))}
  assert.equal((await ext('extension_attach')).ok,true)
  await popup.getByRole('button',{name:'断开连接',exact:true}).click()
  for(let i=0;i<100;i++){if((await ext('extension_status')).result.state==='disconnected')break;await new Promise(resolve=>setTimeout(resolve,20))}
  assert.equal((await ext('extension_status')).result.state,'disconnected');assert.equal(selected.isClosed(),false)
  const privateFiles=await fs.readdir(path.join(temporary,'service','extension-chat'));assert.ok(!privateFiles.includes('state.json'),'owner browser cookies are not materialized into a private profile')
 }finally{
  if(service&&service.exitCode===null){const exited=once(service,'exit');service.stdin.end();await exited}
  await owner?.close();fixture.close();await fs.rm(temporary,{recursive:true,force:true})
 }
})

test('tab relay rejects global cookies/downloads and old socket cleanup cannot end a new pairing',async()=>{
 const bridge=new ExtensionBrowser(),replies=[],commands=[]
 const socket={readyState:WebSocket.OPEN,bufferedAmount:0,send:raw=>replies.push(JSON.parse(raw))}
 const peer={readyState:WebSocket.OPEN,bufferedAmount:0,send:raw=>commands.push(JSON.parse(raw))}
 const pair={client:socket,extension:peer,aliases:new Set(['root']),children:new Set(),browsers:new Set(),tab:{targetId:'selected',url:'https://selected.example/',title:'selected',userAgent:'Chrome/156.0.0.0'}}
 for(const method of ['Network.setCookie','Network.setCookies','Network.getAllCookies','Network.clearBrowserCookies','Page.setDownloadBehavior','Browser.setDownloadBehavior','Storage.getCookies']){
  bridge.fromClient(pair,JSON.stringify({id:replies.length+1,method,params:{url:'https://other.example',domain:'other.example'},sessionId:'root'}));assert.equal(replies.at(-1).error.code,-32000,method)
 }
 assert.equal(commands.length,0)
 let old,current
 try{
  const first=await bridge.pair('scope');old=new WebSocket(first.pairing_url,{origin:'chrome-extension://'+'a'.repeat(32)});await once(old,'open');old.send(JSON.stringify({type:'hello',tab:{targetId:'target-a',title:'A',url:'https://a.example/'}}));await new Promise(resolve=>setImmediate(resolve))
  const second=await bridge.pair('scope');current=new WebSocket(second.pairing_url,{origin:'chrome-extension://'+'b'.repeat(32)});await once(current,'open');current.send(JSON.stringify({type:'hello',tab:{targetId:'target-b',title:'B',url:'https://b.example/'}}))
  for(let index=0;index<100&&bridge.status('scope').state!=='selected';index++)await new Promise(resolve=>setTimeout(resolve,10))
  assert.equal(bridge.status('scope').tab.url,'https://b.example/');assert.equal(bridge.pairs.size,1)
 }finally{old?.terminate();current?.terminate();bridge.closeAll()}
})

test('actual extension worker keeps late attach/error cleanup bound to its generation and resumes rejected child targets',async()=>{
 const source=await fs.readFile(new URL('../../web/public/browser-extension/worker.js',import.meta.url),'utf8')
 const sockets=[],attached=[],detached=[],sent=[],events={};let releaseA
 class Peer{
  static OPEN=1;readyState=1;listeners={};out=[]
  constructor(url){this.url=url;sockets.push(this);queueMicrotask(()=>this.onopen?.())}
  send(raw){this.out.push(JSON.parse(raw))}
  close(){this.readyState=3;queueMicrotask(()=>this.onclose?.())}
  addEventListener(name,listener){this.listeners[name]=listener}
 }
 const listener=name=>({addListener:fn=>{events[name]=fn}})
 const chrome={tabs:{get:async id=>({id}),onRemoved:listener('removed'),onUpdated:listener('updated')},action:{setBadgeText:async()=>{}},runtime:{onMessage:listener('message')},debugger:{getTargets:async()=>[{tabId:1,id:'target-a',title:'A',url:'https://a.example/'},{tabId:2,id:'target-b',title:'B',url:'https://b.example/'}],attach:async target=>{attached.push(target.tabId);if(target.tabId===1)await new Promise(resolve=>{releaseA=resolve})},detach:async target=>{detached.push(target.tabId)},sendCommand:async(target,method,params)=>{sent.push({target,method,params});return {}},onEvent:listener('event'),onDetach:listener('detach')}}
 const context=vm.createContext({chrome,WebSocket:Peer,URL,console,navigator:{userAgent:'Chrome/156.0.0.0'},setTimeout,clearTimeout,queueMicrotask})
 vm.runInContext(source,context)
 await vm.runInContext(`pair('ws://127.0.0.1:12345/extension/${'a'.repeat(64)}',1)`,context)
 sockets[0].onmessage({data:JSON.stringify({type:'approve'})})
 for(let index=0;index<100&&!releaseA;index++)await new Promise(resolve=>setImmediate(resolve))
 assert.ok(releaseA)
 await vm.runInContext(`pair('ws://127.0.0.1:12345/extension/${'b'.repeat(64)}',2)`,context)
 sockets[1].onmessage({data:JSON.stringify({type:'approve'})});await new Promise(resolve=>setImmediate(resolve))
 releaseA();await new Promise(resolve=>setImmediate(resolve));sockets[0].onmessage({data:'old invalid payload'});await new Promise(resolve=>setImmediate(resolve))
 assert.deepEqual(attached,[1,2]);assert.equal(vm.runInContext('approved && selected.id',context),2);assert.ok(detached.includes(1));assert.ok(!detached.includes(2));assert.equal(sockets[1].readyState,1)
 events.event({tabId:2},'Target.attachedToTarget',{sessionId:'child-worker',targetInfo:{type:'worker'},waitingForDebugger:true})
 sockets[1].onmessage({data:JSON.stringify({type:'detach_child',sessionId:'child-worker'})});await new Promise(resolve=>setImmediate(resolve))
 assert.deepEqual(sent.map(item=>item.method),['Runtime.runIfWaitingForDebugger','Target.detachFromTarget']);assert.equal(sent[0].target.tabId,2);assert.equal(sent[0].target.sessionId,'child-worker')
 sockets[1].onmessage({data:JSON.stringify({type:'command',payload:{id:10,sessionId:'root',method:'Target.setAutoAttach',params:{autoAttach:true,flatten:true,waitForDebuggerOnStart:true}}})});await new Promise(resolve=>setImmediate(resolve))
 assert.equal(sent.at(-1).params.filter[0].type,'iframe');assert.equal(sent.at(-1).params.filter.at(-1).exclude,true)
 await vm.runInContext('disconnect()',context)
})
