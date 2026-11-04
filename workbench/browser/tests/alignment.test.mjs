import {test} from 'node:test'
import assert from 'node:assert/strict'
import {createServer} from 'node:http'
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import fs from 'node:fs/promises'
import {existsSync} from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import {chromium} from 'playwright'

const token='alignment-test-private-token-012345678901234567890'
const macChrome='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
const executable=process.env.WORKBENCH_BROWSER_EXECUTABLE_PATH||(existsSync(chromium.executablePath())?undefined:existsSync(macChrome)?macChrome:undefined)

test('private profiles survive restart, iframe targets, download ownership, exact frames and human lease', {timeout:60000},async()=>{
 const root=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-browser-alignment-'))
 const fixture=createServer((request,response)=>{
  const url=new URL(request.url,'http://localhost')
  if(url.pathname==='/payload'){
   response.writeHead(200,{'content-type':'application/octet-stream','content-disposition':'attachment; filename="proof.txt"'})
   response.end('EXACT_DOWNLOAD_中文');return
  }
  response.setHeader('content-type','text/html; charset=utf-8')
  if(url.pathname==='/login'){
   response.setHeader('set-cookie','fixture_session=confirmed; Path=/; SameSite=Lax')
   response.end('<title>Fixture login</title><script>localStorage.setItem("fixture_login","yes")</script><h1>Fixture login complete</h1>')
  }else if(url.pathname==='/state')response.end(`<title>State</title><h1>Cookie ${request.headers.cookie||'none'}</h1><p id="state"></p><script>document.querySelector('#state').textContent='Storage '+(localStorage.getItem('fixture_login')||'none')</script><a href="/payload" download>Download proof</a>`)
  else if(url.pathname==='/frames')response.end('<title>Frames</title><h1>Outer page</h1><iframe src="/inner" title="Form frame"></iframe>')
  else if(url.pathname==='/inner')response.end('<h2>Inner form</h2><label>Inside<input></label><button onclick="document.querySelector(\'h2\').textContent=document.querySelector(\'input\').value">Apply inside</button>')
  else response.end('<h1>Default</h1>')
 })
 fixture.listen(0,'127.0.0.1');await once(fixture,'listening')
 const base=`http://127.0.0.1:${fixture.address().port}`
 let child,address,n=0
 async function start(){
  child=spawn(process.execPath,['dist/server.js'],{cwd:new URL('..',import.meta.url),stdio:['pipe','pipe','inherit'],env:{...process.env,WORKBENCH_BROWSER_DATA_DIR:root,WORKBENCH_BROWSER_TOKEN:token,WORKBENCH_BROWSER_HEADLESS:'1',...(executable?{WORKBENCH_BROWSER_EXECUTABLE_PATH:executable}:{})}})
  address=await new Promise((resolve,reject)=>{let text='';const timer=setTimeout(()=>reject(Error('startup timeout')),10000);child.once('exit',code=>{clearTimeout(timer);reject(Error('early service exit '+code))});child.stdout.on('data',c=>{text+=c;if(text.includes('\n')){clearTimeout(timer);resolve(JSON.parse(text.split('\n')[0]).address)}})})
 }
 const post=async(route,body)=>(await fetch(address+route,{method:'POST',headers:{authorization:`Bearer ${token}`,'content-type':'application/json'},body:JSON.stringify(body)})).json()
 const command=(tool,args={},session='profile-chat',run='original-run')=>post('/command',{session,run,tool,args,call:`call-${n++}`})
 async function stop(){if(child&&child.exitCode===null){const done=once(child,'exit');child.stdin.end();await done}}
 try{
  await start()
  const logged=await command('browser_navigate',{url:base+'/login'});assert.equal(logged.ok,true,JSON.stringify(logged))
  const state=await command('browser_navigate',{url:base+'/state'});assert.match(state.result.tree,/fixture_session=confirmed/);assert.match(state.result.tree,/Storage yes/)
  const foreign=await command('browser_navigate',{url:base+'/state'},'other-chat');assert.doesNotMatch(foreign.result.tree,/fixture_session=confirmed/);assert.match(foreign.result.tree,/Storage none/)
  const frame=await command('browser_navigate',{url:base+'/frames'});assert.match(frame.result.tree,/Inner form/)
  const input=frame.result.elements.find(e=>e.label==='Inside');assert.equal(input.frame_id,'f1')
  const filled=await command('browser_fill',{revision:frame.result.revision,target:input.target,value:'FRAME_EXACT'})
  assert.equal(filled.ok,true,JSON.stringify(filled));assert.match(filled.result.tree,/FRAME_EXACT/)
  const button=filled.result.elements.find(e=>e.label==='Apply inside')
  const clicked=await command('browser_click',{revision:filled.result.revision,target:button.target});assert.equal(clicked.ok,true,JSON.stringify(clicked));assert.match(clicked.result.tree,/heading "FRAME_EXACT"/)
  await command('browser_navigate',{url:base+'/state'})
  const viewed=await post('/view',{session:'profile-chat'});assert.equal(viewed.ok,true,JSON.stringify(viewed))
  const frozen=await post('/capture',{session:'profile-chat',view_id:viewed.result.view_id,frame_seq:viewed.result.frame_seq})
  assert.equal(frozen.ok,true,JSON.stringify(frozen));assert.equal(frozen.result.image,viewed.result.image)
  assert.equal((await post('/capture',{session:'other-chat',view_id:viewed.result.view_id,frame_seq:viewed.result.frame_seq})).ok,false)
  const claimed=await post('/control',{session:'profile-chat',action:'takeover'});assert.equal(claimed.ok,true)
  const blocked=await command('browser_navigate',{url:base+'/login'});assert.equal(blocked.ok,false);assert.match(blocked.error,/human control/)
  await post('/cancel',{run:'original-run'})
  assert.equal((await post('/view',{session:'profile-chat'})).result.open,true,'takeover preserves the idle page while the model is cancelled')
  assert.equal((await post('/capture',{session:'profile-chat',view_id:viewed.result.view_id,frame_seq:viewed.result.frame_seq})).ok,false,'lease change invalidates old displayed frames')
  await post('/control',{session:'profile-chat',action:'release'})
  assert.equal((await command('browser_snapshot')).ok,false,'release must not reactivate a cancelled run')
  const resumed=await command('browser_snapshot',{},'profile-chat','resumed-run');assert.equal(resumed.ok,true)
  const link=resumed.result.elements.find(e=>e.label==='Download proof')
  const started=await command('browser_click',{revision:resumed.result.revision,target:link.target},'profile-chat','resumed-run');assert.equal(started.ok,true,JSON.stringify(started))
  let download
  for(let i=0;i<100;i++){const list=await post('/downloads',{session:'profile-chat',action:'list'});download=list.result.downloads.find(d=>d.status==='ready');if(download)break;await new Promise(r=>setTimeout(r,20))}
  assert.equal(download?.name,'proof.txt')
  const read=await post('/downloads',{session:'profile-chat',action:'read',download_id:download.id});assert.equal(Buffer.from(read.result.data,'base64').toString(),'EXACT_DOWNLOAD_中文')
  assert.equal((await post('/downloads',{session:'other-chat',action:'read',download_id:download.id})).ok,false)
  await stop();await start()
  const restored=await command('browser_navigate',{url:base+'/state'},'profile-chat','restart-run');assert.match(restored.result.tree,/fixture_session=confirmed/);assert.match(restored.result.tree,/Storage yes/)
  const persisted=await post('/downloads',{session:'profile-chat',action:'read',download_id:download.id});assert.equal(persisted.ok,true)
  await post('/downloads',{session:'profile-chat',action:'delete',download_id:download.id})
  assert.equal((await post('/downloads',{session:'profile-chat',action:'read',download_id:download.id})).ok,false)
  assert.equal((await post('/profile',{session:'profile-chat',action:'clear',input_id:'clear-once'})).ok,true)
  const cleared=await command('browser_navigate',{url:base+'/state'},'profile-chat','restart-run');assert.doesNotMatch(cleared.result.tree,/fixture_session=confirmed/);assert.match(cleared.result.tree,/Storage none/)
  const files=await fs.readdir(path.join(root,'profile-chat'));assert.ok(!files.some(name=>name.endsWith('.download')))
 }finally{await stop();fixture.close();await fs.rm(root,{recursive:true,force:true})}
})
