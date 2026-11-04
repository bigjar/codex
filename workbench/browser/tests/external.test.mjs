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

test('explicit loopback CDP tab scope, native dimensions, selection, disconnect and cancel preserve owner browser', {timeout:45000},async()=>{
 const temporary=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-cdp-fixture-'))
 const userData=path.join(temporary,'owner'),privateData=path.join(temporary,'service')
 const token='cdp-fixture-private-token-012345678901234567890'
 let hits=0,browserProcess,service,owner
 const fixture=createServer((request,response)=>{
  if(request.url==='/hit'){hits++;response.end('hit');return}
  response.setHeader('content-type','text/html')
  response.end(`<title>Selected fixture</title><h1>Selected fixture ${request.url}</h1><label>Name<input></label><button disabled onclick="fetch('/hit')">Delayed side effect</button><script>setTimeout(()=>document.querySelector('button').disabled=false,3500)</script>`)
 })
 fixture.listen(0,'127.0.0.1');await once(fixture,'listening')
 const url=`http://127.0.0.1:${fixture.address().port}`
 try{
  const binary=process.env.WORKBENCH_BROWSER_EXECUTABLE_PATH||(existsSync(chromium.executablePath())?chromium.executablePath():'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome')
  browserProcess=spawn(binary,['--headless','--no-sandbox','--remote-debugging-port=0',`--user-data-dir=${userData}`,'--window-size=1000,700','about:blank'],{stdio:['ignore','ignore','pipe']})
  let port
  for(let i=0;i<200;i++){try{port=(await fs.readFile(path.join(userData,'DevToolsActivePort'),'utf8')).split('\n')[0];break}catch{await new Promise(r=>setTimeout(r,50))}}
  assert.ok(port,'temporary Chromium CDP must start')
  const endpoint=`http://127.0.0.1:${port}`
  owner=await chromium.connectOverCDP(endpoint,{noDefaults:true})
  const context=owner.contexts()[0],selected=await context.newPage(),unrelated=await context.newPage()
  await selected.goto(url+'/selected');await unrelated.goto(url+'/unrelated')
  const ownerCount=context.pages().length
  service=spawn(process.execPath,['dist/server.js'],{cwd:new URL('..',import.meta.url),stdio:['pipe','pipe','inherit'],env:{...process.env,WORKBENCH_BROWSER_TOKEN:token,WORKBENCH_BROWSER_DATA_DIR:privateData,WORKBENCH_BROWSER_HEADLESS:'1'}})
  const address=await new Promise((resolve,reject)=>{let output='';const timer=setTimeout(()=>reject(Error('service startup timeout')),10000);service.once('exit',code=>{clearTimeout(timer);reject(Error('early exit '+code))});service.stdout.on('data',c=>{output+=c;if(output.includes('\n')){clearTimeout(timer);resolve(JSON.parse(output.split('\n')[0]).address)}})})
  const post=async(route,body)=>(await fetch(address+route,{method:'POST',headers:{authorization:`Bearer ${token}`,'content-type':'application/json'},body:JSON.stringify(body)})).json()
  let n=0
  const ext=(action,body={},session='chosen-chat')=>post('/external',{session,action,input_id:`external-${n++}`,...body})
  const command=(tool,args={},run='chosen-run')=>post('/command',{session:'chosen-chat',run,tool,args,call:`call-${n++}`})
  for(const invalid of ['https://127.0.0.1:9222','http://example.com:9222','http://127.0.0.1:9222/json/version','http://user:pass@127.0.0.1:9222'])assert.equal((await ext('list',{endpoint:invalid})).ok,false)
  const listed=await ext('list',{endpoint});assert.equal(listed.ok,true,JSON.stringify(listed));assert.equal(listed.result.tabs.length,2)
  const chosen=listed.result.tabs.find(tab=>tab.url===url+'/selected');assert.ok(chosen)
  assert.equal((await ext('attach',{candidate_id:chosen.candidate_id},'foreign-chat')).ok,false)
  assert.equal((await ext('attach',{candidate_id:chosen.candidate_id})).ok,true)
  const view=await post('/view',{session:'chosen-chat'});assert.equal(view.ok,true,JSON.stringify(view));assert.equal(view.result.tabs.length,1);assert.equal(view.result.url,url+'/selected');assert.equal(view.result.width,await selected.evaluate(()=>innerWidth));assert.equal(view.result.height,await selected.evaluate(()=>innerHeight))
  assert.equal((await post('/profile',{session:'chosen-chat',action:'clear',input_id:'never-clear-owner'})).ok,false)
  await selected.evaluate(()=>{const range=document.createRange();range.selectNodeContents(document.querySelector('h1'));const selection=getSelection();selection.removeAllRanges();selection.addRange(range)})
  const selection=await post('/selection',{session:'chosen-chat',view_id:view.result.view_id});assert.equal(selection.ok,true,JSON.stringify(selection));assert.match(selection.result.selections[0].text,/Selected fixture/);assert.equal(selection.result.selections[0].frame_url,url+'/selected')
  await post('/control',{session:'chosen-chat',action:'release'})
  const snap=await command('browser_snapshot');assert.equal(snap.ok,true,JSON.stringify(snap));assert.equal(snap.result.elements.filter(e=>e.tag==='input').length,1)
  assert.equal((await command('browser_tab_open',{url:url+'/unrelated'})).ok,false)
  assert.equal(context.pages().length,ownerCount,'no extra tab can be opened through selected-tab authority')
  const typed=await command('browser_fill',{revision:snap.result.revision,target:snap.result.elements.find(e=>e.tag==='input').target,value:'SELECTED_ONLY'})
  assert.equal(typed.ok,true,JSON.stringify(typed));assert.equal(await selected.locator('input').inputValue(),'SELECTED_ONLY');assert.equal(await unrelated.locator('input').inputValue(),'')
  const closed=await command('browser_close');assert.equal(closed.ok,true);assert.equal(selected.isClosed(),false);assert.equal(unrelated.isClosed(),false);assert.equal(owner.isConnected(),true)
  const again=await ext('list',{endpoint}),candidate=again.result.tabs.find(tab=>tab.url===url+'/selected')
  assert.equal((await ext('attach',{candidate_id:candidate.candidate_id})).ok,true)
  await post('/control',{session:'chosen-chat',action:'release'})
  // Reload the selected fixture so the approved click is still auto-waiting.
  const delayed=await command('browser_navigate',{url:url+'/selected'},'cancel-run')
  const button=delayed.result.elements.find(e=>e.tag==='button')
  const pending=command('browser_click',{revision:delayed.result.revision,target:button.target},'cancel-run')
  await new Promise(r=>setTimeout(r,150));await post('/cancel',{run:'cancel-run'})
  const result=await pending;assert.equal(result.ok,false);assert.equal(result.outcome_unknown,true)
  assert.equal(selected.isClosed(),false);assert.equal(unrelated.isClosed(),false)
  await new Promise(r=>setTimeout(r,4000));assert.equal(hits,0,'disconnect must stop an auto-waiting click before its target becomes enabled')
  assert.equal(context.pages().length,ownerCount)
  assert.equal((await fetch(endpoint+'/json/version')).ok,true,'the independently owned Chromium remains running')
  const files=await fs.readdir(path.join(privateData,'chosen-chat'));assert.ok(!files.includes('state.json'),'external cookies are never copied into the workbench profile')
 }finally{
  if(service&&service.exitCode===null){const exited=once(service,'exit');service.stdin.end();await exited}
  if(owner?.isConnected())await owner.close()
  if(browserProcess&&browserProcess.exitCode===null){const exited=once(browserProcess,'exit');browserProcess.kill('SIGTERM');await exited}
  fixture.close();await fs.rm(temporary,{recursive:true,force:true})
 }
})
