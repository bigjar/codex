import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { existsSync } from 'node:fs'
import { chromium } from 'playwright'

const token = 'test-token-only-for-local-browser-service-0123456789'
const macChrome = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
const executable = process.env.WORKBENCH_BROWSER_EXECUTABLE_PATH || (existsSync(chromium.executablePath()) ? undefined : existsSync(macChrome) ? macChrome : undefined)

test('real browser: form loop, isolation, stale references, deduplication, auth, cancellation and timeout', { timeout: 45000 }, async () => {
  const submissions = []
  const fixture = createServer((request, response) => {
    const url = new URL(request.url, 'http://localhost')
    response.setHeader('content-type','text/html')
    if (url.pathname === '/submit') {
      submissions.push(url.searchParams.get('name'))
      response.end(`<title>Result</title><h1>Saved ${url.searchParams.get('name')}</h1>`)
    } else if (url.pathname === '/popup') {
      response.end('<title>Search</title><form action="/results" target="_blank"><label>Search<input name="q"></label><button>Search</button></form>')
    } else if (url.pathname === '/results') {
      response.end(`<title>Search results</title><h1>Results for ${url.searchParams.get('q')}</h1><a href="/watch" target="_blank">First video</a>`)
    } else if (url.pathname === '/watch') {
      response.end('<title>Video</title><h1>First video page</h1>')
    } else if (url.pathname === '/delayed') {
      response.end('<title>Delayed</title><button disabled onclick="fetch(\'/submit?name=late\')">Submit later</button><script>setTimeout(()=>document.querySelector("button").disabled=false,7000)</script>')
    } else {
      response.end('<title>Form</title><style>input{position:absolute;left:40px;top:60px;width:200px;height:30px}button{position:absolute;left:40px;top:120px}</style><form action="/submit"><label>Name<input name="name"></label><button>Save</button></form>')
    }
  })
  fixture.listen(0, '127.0.0.1'); await once(fixture, 'listening')
  const url = `http://127.0.0.1:${fixture.address().port}`
  const child = spawn(process.execPath, [process.env.WORKBENCH_BROWSER_SERVICE || 'dist/server.js'], { cwd: new URL('..',import.meta.url), stdio: ['pipe','pipe','inherit'], env: { ...process.env, WORKBENCH_BROWSER_TOKEN: token, WORKBENCH_BROWSER_HEADLESS: '1', WORKBENCH_BROWSER_TIMEOUT_MS: '4000', ...(executable ? {WORKBENCH_BROWSER_EXECUTABLE_PATH:executable} : {}) } })
  const exited = once(child,'exit')
  try {
    const address = await new Promise((resolve,reject) => {
      let output = ''
      const timer = setTimeout(()=>reject(Error('startup timeout')),10000)
      child.once('exit',code=>{clearTimeout(timer);reject(Error('service exited '+code))})
      child.stdout.on('data', chunk=>{output+=chunk;if(output.includes('\n')){clearTimeout(timer);resolve(JSON.parse(output.split('\n')[0]).address)}})
    })
    async function post(path, value, headers = {}) {
      return await fetch(address + path, {method:'POST', headers:{'authorization':`Bearer ${token}`,'content-type':'application/json',...headers}, body:JSON.stringify(value)})
    }
    let next = 0
    async function command(tool,args={}, session='chat-a', run='run-a', call=`call-${next++}`) {
      return await (await post('/command',{session,run,call,tool,args})).json()
    }
    async function view(session='chat-a',after) {return (await (await post('/view',{session,after})).json()).result}
    async function input(session,action,args={}) {return (await post('/input',{session,input_id:`input-${next++}`,action,...args})).json()}
    assert.equal((await post('/command',{}, {'authorization':'Bearer wrong'})).status,403)
    assert.equal((await post('/command',{}, {'origin':url})).status,403)
    assert.equal((await command('browser_navigate',{url:'file:///etc/passwd'})).ok,false)
    assert.equal((await command('browser_snapshot',{},'not-open')).ok,false)
    assert.deepEqual(await view('not-open'),{open:false})
    const opened = await command('browser_navigate',{url})
    assert.equal(opened.ok,true,JSON.stringify(opened))
    assert.match(opened.result.tree,/textbox "Name"/)
    const preview=await view()
    assert.equal(preview.open,true)
    assert.match(preview.image,/^\/9j\//)
    assert.equal(preview.width,1280)
    const inputTarget = opened.result.elements.find(element=>element.tag==='input').target
    const filled = await command('browser_fill',{revision:opened.result.revision,target:inputTarget,value:'Alice'})
    assert.equal(filled.ok,true,JSON.stringify(filled))
    assert.match(filled.result.tree,/Alice/)
    const stale = await command('browser_click',{revision:opened.result.revision,target:inputTarget})
    assert.equal(stale.ok,false)
    assert.match(stale.error,/Stale/)
    const other = await command('browser_navigate',{url},'chat-b','run-b')
    assert.equal(other.ok,true)
    assert.doesNotMatch(other.result.tree,/Alice/)
    const button = filled.result.elements.find(element=>element.tag==='button').target
    const args = {revision:filled.result.revision,target:button}
    const [saved, duplicate] = await Promise.all([
      command('browser_click',args,'chat-a','run-a','submit-once'),
      command('browser_click',args,'chat-a','run-a','submit-once'),
    ])
    assert.equal(saved.ok,true,JSON.stringify(saved))
    assert.deepEqual(duplicate,saved)
    assert.match(saved.result.tree,/Saved Alice/)
    assert.deepEqual(submissions,['Alice'])

    const keyPage = await command('browser_navigate',{url},'keyboard-chat','keyboard-run')
    assert.equal(keyPage.ok,true)
    const filtered = await command('browser_snapshot',{filter:'Name'},'keyboard-chat','keyboard-run')
    assert.equal(filtered.ok,true)
    assert.equal(filtered.result.elements.length,1)
    assert.equal(filtered.result.elements[0].tag,'input')
    const typed = await command('browser_fill',{revision:filtered.result.revision,target:filtered.result.elements[0].target,value:'Bob'},'keyboard-chat','keyboard-run')
    const submitted = await command('browser_press_key',{revision:typed.result.revision,target:typed.result.elements.find(element=>element.tag==='input').target,key:'Enter'},'keyboard-chat','keyboard-run')
    assert.equal(submitted.ok,true,JSON.stringify(submitted))
    assert.match(submitted.result.tree,/Saved Bob/)
    assert.deepEqual(submissions,['Alice','Bob'])

    // The panel and model share one page; viewing preserves model refs, while
    // trusted human input invalidates them and requires a fresh model snapshot.
    const humanView=await view('chat-b')
    assert.equal((await input('chat-b','click',{view_id:humanView.view_id,x:80,y:75})).ok,true)
    const focused=await view('chat-b')
    assert.notEqual(focused.view_id,humanView.view_id)
    assert.equal((await input('chat-b','text',{view_id:humanView.view_id,text:'stale'})).ok,false)
    assert.equal((await input('chat-b','text',{view_id:focused.view_id,text:'Carol'})).ok,true)
    const invalidated=await command('browser_fill',{revision:other.result.revision,target:other.result.elements.find(element=>element.tag==='input').target,value:'should not type'},'chat-b','run-b')
    assert.match(invalidated.error,/Stale/)
    const observed=await command('browser_snapshot',{},'chat-b','run-b')
    assert.match(observed.result.tree,/Carol/)
    const enterView=await view('chat-b')
    assert.equal((await input('chat-b','key',{view_id:enterView.view_id,key:'Enter'})).ok,true)
    const humanSaved=await command('browser_snapshot',{},'chat-b','run-b')
    assert.match(humanSaved.result.tree,/Saved Carol/)
    assert.deepEqual(submissions,['Alice','Bob','Carol'])
    assert.equal((await input('chat-b','click',{view_id:(await view('chat-b')).view_id,x:-1,y:0})).ok,false)
    assert.equal((await input('bad-url','navigate',{url:'file:///etc/passwd'})).ok,false)
    assert.equal((await view('chat-a')).url,saved.result.url)
    const idleFrame=await view('chat-b')
    await new Promise(resolve=>setTimeout(resolve,6500))
    const resumedFrame=await view('chat-b',idleFrame.frame_seq)
    assert.equal(resumedFrame.view_id,idleFrame.view_id)
    assert.match(resumedFrame.image,/^\/9j\//,'resume the same static page after the view channel sleeps')
    const ended=await (await post('/finish',{run:'run-a'})).json()
    assert.equal(ended.preserved,1)
    assert.equal((await view('chat-a')).url,saved.result.url)
    assert.equal((await command('browser_snapshot',{},'chat-a','run-a')).ok,false,'no new calls from a finished run')
    assert.equal((await command('browser_snapshot',{},'chat-a','next-run')).ok,true)
    const preserved=await view('chat-a')
    assert.equal((await input('chat-a','navigate',{url})).ok,true,'human navigation after model failure retains the same session')
    assert.notEqual((await view('chat-a')).view_id,preserved.view_id)

    const search = await command('browser_navigate',{url:url+'/popup'},'popup-chat','popup-run')
    const searchFilled = await command('browser_fill',{revision:search.result.revision,target:search.result.elements.find(element=>element.tag==='input').target,value:'玉观音'},'popup-chat','popup-run')
    const results = await command('browser_press_key',{revision:searchFilled.result.revision,target:searchFilled.result.elements.find(element=>element.tag==='input').target,key:'Enter'},'popup-chat','popup-run')
    assert.equal(results.ok,true,JSON.stringify(results))
    assert.match(results.result.url,/\/results\?q=/)
    assert.match(results.result.tree,/Results for 玉观音/)
    const watch = await command('browser_click',{revision:results.result.revision,target:results.result.elements[0].target},'popup-chat','popup-run')
    assert.equal(watch.ok,true,JSON.stringify(watch))
    assert.match(watch.result.url,/\/watch$/)
    assert.match(watch.result.tree,/First video page/)

    // A disabled button waits for actionability. Cancel both the active call and
    // a command queued behind it; enabling the button later must not submit.
    const delayed = await command('browser_navigate',{url:url+'/delayed'},'cancel-chat','cancel-run')
    const delayedButton = delayed.result.elements.find(element=>element.tag==='button').target
    const waiting = command('browser_click',{revision:delayed.result.revision,target:delayedButton},'cancel-chat','cancel-run')
    const queued = command('browser_snapshot',{},'cancel-chat','cancel-run')
    await new Promise(resolve=>setTimeout(resolve,200))
    assert.equal((await (await post('/cancel',{run:'cancel-run'})).json()).ok,true)
    const interrupted = await waiting
    assert.equal(interrupted.ok,false)
    assert.equal(interrupted.outcome_unknown,true)
    assert.equal((await queued).ok,false)
    assert.equal((await command('browser_navigate',{url},'cancel-chat','cancel-run')).ok,false)
    const failureWaiting=await command('browser_navigate',{url:url+'/delayed'},'failed-active','failed-active-run')
    const failureAction=command('browser_click',{revision:failureWaiting.result.revision,target:failureWaiting.result.elements[0].target},'failed-active','failed-active-run')
    const failureQueued=command('browser_snapshot',{},'failed-active','failed-active-run')
    await new Promise(resolve=>setTimeout(resolve,200))
    assert.equal((await (await post('/finish',{run:'failed-active-run'})).json()).preserved,0)
    assert.equal((await failureAction).outcome_unknown,true)
    assert.equal((await failureQueued).ok,false)
    const reopened = await command('browser_navigate',{url},'cancel-chat','new-run')
    assert.equal(reopened.ok,true)

    const pending = await command('browser_navigate',{url:url+'/delayed'},'timeout-chat','timeout-run')
    const timedOut = await command('browser_click',{revision:pending.result.revision,target:pending.result.elements[0].target},'timeout-chat','timeout-run')
    assert.equal(timedOut.ok,false)
    assert.equal(timedOut.outcome_unknown,true)
    await new Promise(resolve=>setTimeout(resolve,7200))
    assert.deepEqual(submissions,['Alice','Bob','Carol'],'cancelled/timed-out calls must never execute late')
    assert.equal((await command('browser_close',{},'chat-b','run-b')).ok,true)
    assert.equal((await command('browser_snapshot',{},'chat-b','run-b')).ok,false)
    assert.equal((await (await post('/shutdown',{})).json()).ok,true)
    const [code] = await Promise.race([exited,new Promise((_,reject)=>setTimeout(()=>reject(Error('service shutdown timeout')),3000))])
    assert.equal(code,0)
  } finally {
    child.stdin.end()
    if(child.exitCode === null) child.kill('SIGTERM')
    if(child.exitCode === null) await Promise.race([exited,new Promise(resolve=>setTimeout(resolve,3000))])
    if(child.exitCode === null) child.kill('SIGKILL')
    await new Promise(resolve=>fixture.close(resolve))
  }
})

test('real screenshot, retained popups, typed tabs, file bytes and stale upload rejection',{timeout:30000},async()=>{
 const received=[]
 const fixture=createServer(async(req,res)=>{
  if(req.url==='/upload'){const chunks=[];for await(const c of req)chunks.push(c);received.push(Buffer.concat(chunks).toString());res.end('accepted');return}
  res.setHeader('content-type','text/html');res.end('<title>Canvas and upload</title><canvas id="graphic" width="300" height="100"></canvas><script>const c=graphic.getContext("2d");c.fillStyle="red";c.fillRect(0,0,300,100)</script><a href="/second" target="_blank">Open second tab</a><label>Evidence files<input type="file" multiple id="files"></label><button onclick="const form=new FormData();for(const f of files.files)form.append(\'evidence\',f);fetch(\'/upload\',{method:\'POST\',body:form})">Upload selected</button>')
 });fixture.listen(0,'127.0.0.1');await once(fixture,'listening');const url=`http://127.0.0.1:${fixture.address().port}`
 const child=spawn(process.execPath,['dist/server.js'],{cwd:new URL('..',import.meta.url),stdio:['pipe','pipe','inherit'],env:{...process.env,WORKBENCH_BROWSER_TOKEN:token,WORKBENCH_BROWSER_HEADLESS:'1',...(executable?{WORKBENCH_BROWSER_EXECUTABLE_PATH:executable}:{})}})
 try{
  const address=await new Promise((resolve,reject)=>{let output='';const timer=setTimeout(()=>reject(Error('startup timeout')),10000);child.stdout.on('data',c=>{output+=c;if(output.includes('\n')){clearTimeout(timer);resolve(JSON.parse(output.split('\n')[0]).address)}})})
  let n=0;const post=async(path,value)=>(await fetch(address+path,{method:'POST',headers:{authorization:`Bearer ${token}`,'content-type':'application/json'},body:JSON.stringify(value)})).json()
  const command=async(tool,args={},session='tabs')=>post('/command',{session,run:'run-tabs',call:`call-${n++}`,tool,args});const input=async(action,args={})=>post('/input',{session:'tabs',input_id:`human-${n++}`,action,...args})
  const opened=await command('browser_tab_open',{url});assert.equal(opened.ok,true,JSON.stringify(opened));assert.equal(opened.result.tabs.length,1,'first explicit tab must not leave an extra blank tab')
  const original=opened.result.tab_id
  const image=await command('browser_screenshot');assert.equal(image.ok,true,JSON.stringify(image));assert.equal(image.result.tab_id,original);const jpeg=Buffer.from(image.result.image,'base64');assert.deepEqual([...jpeg.subarray(0,3)],[255,216,255]);assert.ok(jpeg.length>1000&&jpeg.length<=500000)
  const link=image.result.elements.find(e=>e.tag==='a');const popup=await command('browser_click',{revision:image.result.revision,target:link.target});assert.equal(popup.ok,true,JSON.stringify(popup));assert.equal(popup.result.tabs.length,2);assert.notEqual(popup.result.tab_id,original)
  const foreign=await command('browser_tab_select',{revision:popup.result.revision,tab_id:original},'foreign');assert.equal(foreign.ok,false)
  const selected=await command('browser_tab_select',{revision:popup.result.revision,tab_id:original});assert.equal(selected.ok,true);assert.equal(selected.result.tab_id,original)
  let active=selected
  for(let i=0;i<6;i++){
    const [frame,next]=await Promise.all([post('/view',{session:'tabs'}),command('browser_tab_select',{revision:active.result.revision,tab_id:i%2===0?popup.result.tab_id:original})])
    assert.equal(next.ok,true,JSON.stringify(next));active=next
    if(frame.ok&&frame.result.image){assert.equal(frame.result.tabs.find(t=>t.tab_id===frame.result.tab_id).url,frame.result.url,'preview pixels and metadata must belong to the same tab')}
  }
  const latest=active
  const stale=await command('browser_upload',{revision:image.result.revision,target:image.result.elements.find(e=>e.type==='file').target,files:[{name:'old.txt',mime_type:'text/plain',data:Buffer.from('OLD').toString('base64')}]});assert.equal(stale.ok,false);assert.match(stale.error,/Stale/)
  const file=latest.result.elements.find(e=>e.type==='file');const upload=await command('browser_upload',{revision:latest.result.revision,target:file.target,files:[{name:'sample.txt',mime_type:'text/plain',data:Buffer.from('EXACT_UPLOAD_BYTES_中文').toString('base64')}]});assert.equal(upload.ok,true,JSON.stringify(upload));assert.equal(received.length,0,'setting a file does not silently click submit')
  await command('browser_click',{revision:upload.result.revision,target:upload.result.elements.find(e=>e.tag==='button').target});for(let i=0;i<100&&!received.length;i++)await new Promise(r=>setTimeout(r,20));assert.match(received[0],/EXACT_UPLOAD_BYTES_中文/);assert.match(received[0],/filename="sample.txt"/)
  const view=(await post('/view',{session:'tabs'})).result;assert.equal(view.tabs.length,2);assert.equal(view.uploads[0].label,'Evidence files')
  const bad=await input('tab_select',{view_id:view.view_id,tab_id:'foreign-tab'});assert.equal(bad.ok,false);assert.equal((await post('/view',{session:'tabs'})).result.open,true,'invalid tab must preserve existing context')
  const manual=await input('upload',{view_id:view.view_id,input_index:0,files:[{name:'manual.bin',mime_type:'application/octet-stream',data:Buffer.from('MANUAL_BYTES').toString('base64')}]});assert.equal(manual.ok,true,JSON.stringify(manual))
  const fresh=await command('browser_snapshot');await command('browser_click',{revision:fresh.result.revision,target:fresh.result.elements.find(e=>e.tag==='button').target});for(let i=0;i<100&&received.length<2;i++)await new Promise(r=>setTimeout(r,20));assert.match(received[1],/MANUAL_BYTES/)
  const snap=await command('browser_snapshot');const closed=await command('browser_tab_close',{revision:snap.result.revision,tab_id:original});assert.equal(closed.ok,true);assert.equal(closed.result.tabs.length,1)
  let current=closed;for(let i=1;i<8;i++)current=await command('browser_tab_open',{url});assert.equal(current.result.tabs.length,8);const limit=await command('browser_tab_open',{url});assert.equal(limit.ok,false);assert.equal((await command('browser_tabs')).result.tabs.length,8)
 }finally{child.stdin.end();await Promise.race([once(child,'exit'),new Promise(r=>setTimeout(r,4000))]);child.kill();fixture.close()}
})
