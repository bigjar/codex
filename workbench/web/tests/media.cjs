const {openUtility}=require('./ui-navigation.cjs')
// Real Rust media routes and Chromium; only synthetic local audio/image service.
const {chromium}=require('playwright'),assert=require('node:assert/strict'),{createServer}=require('node:http'),{once}=require('node:events')
function wav(){const bytes=Buffer.alloc(1644);bytes.write('RIFF');bytes.writeUInt32LE(1636,4);bytes.write('WAVEfmt ',8);bytes.writeUInt32LE(16,16);bytes.writeUInt16LE(1,20);bytes.writeUInt16LE(1,22);bytes.writeUInt32LE(8000,24);bytes.writeUInt32LE(16000,28);bytes.writeUInt16LE(2,32);bytes.writeUInt16LE(16,34);bytes.write('data',36);bytes.writeUInt32LE(1600,40);return bytes}
// Exercise the actual React component and shared ownership module with a fully
// controlled device/host fixture. A stopped recorder deliberately queues onstop:
// lifecycle cleanup must release hardware and ownership before that callback.
async function recorderLifecycle(browser){
 const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),{createServer:createVite}=await import('vite'),react=(await import('@vitejs/plugin-react')).default
 const web=path.resolve(__dirname,'..'),temp=fs.mkdtempSync(path.join(os.tmpdir(),'nexus-media-recorder-ui-'))
 let server,page,current,serial=0;const requests=[],errors=[]
 const publicLease=value=>{if(!value)return null;const copy={...value};delete copy.lease_token;return copy}
 try{
  fs.writeFileSync(path.join(temp,'index.html'),'<html><meta charset="utf-8"><div id="root"></div><script type="module" src="/main.tsx"></script></html>')
  fs.writeFileSync(path.join(temp,'main.tsx'),`import React,{useState}from'react';import{createRoot}from'react-dom/client';import{MediaPanel}from${JSON.stringify(path.join(web,'src/components/MediaPanel.tsx'))};function Fixture(){const[flags,setFlags]=useState({disabled:false,visible:true,threadId:'manual-recorder-a',mounted:true});window.__mediaFlags=setFlags;return <div hidden={!flags.visible}>{flags.mounted?<MediaPanel projectId="recorder-fixture" threadId={flags.threadId} disabled={flags.disabled} visible={flags.visible} onTranscript={()=>{}} onReference={()=>{}}/>:null}</div>};createRoot(document.getElementById('root')).render(<Fixture/>);`)
  server=await createVite({configFile:false,root:temp,cacheDir:path.join(temp,'vite-cache'),plugins:[react()],resolve:{alias:{react:path.join(web,'node_modules/react'),'react-dom':path.join(web,'node_modules/react-dom')}},server:{host:'127.0.0.1',port:0,fs:{allow:[temp,web]}}});await server.listen()
  page=await browser.newPage({viewport:{width:1280,height:1000}});page.setDefaultTimeout(15000);page.on('pageerror',error=>errors.push(String(error)))
  await page.route('**/api/**',async route=>{
   const request=route.request(),url=new URL(request.url())
   if(url.pathname==='/api/runtime/media-settings'&&request.method()==='GET'){await route.fulfill({json:{base_url:null,has_api_key:true,transcription_enabled:true,speech_enabled:false,image_generation_enabled:false,image_edit_enabled:false,transcription_model:'fixture',speech_model:'fixture',image_model:'fixture',voice:'fixture',image_response_format:false}});return}
   if(url.pathname==='/api/runtime/projects/recorder-fixture/dev/media'&&request.method()==='GET'){await route.fulfill({json:{root:'/synthetic/recorder',project_fingerprint:'a'.repeat(64),operations:[]}});return}
   if(url.pathname==='/api/runtime/voice-lease'){
    if(request.method()==='GET'){await route.fulfill({json:{lease:publicLease(current)}});return}
    const body=request.postDataJSON();requests.push(body)
    if(body.action==='acquire'){
     assert.equal(body.purpose,'dictation');assert.equal(body.root,'/synthetic/recorder');assert.equal(body.expected_project_fingerprint,'a'.repeat(64))
     if(current&&current.status!=='released'){await route.fulfill({json:{acquired:false,lease:publicLease(current)}});return}
     current={status:'active',purpose:body.purpose,instance_id:body.instance_id,generation:'fixture-generation-'+(++serial),lease_token:'synthetic-token-'+serial,project_id:body.project_id,thread_id:body.thread_id,root:body.root,project_fingerprint:body.expected_project_fingerprint,expires_at:new Date(Date.now()+10000).toISOString()}
     await route.fulfill({json:{acquired:true,lease:{...current}}});return
    }
    for(const key of ['instance_id','generation','lease_token'])assert.equal(body[key],current[key],'old callback must never release a newer owner')
    if(body.action==='release')current={...current,status:'released'};else assert.equal(body.action,'heartbeat')
    await route.fulfill({json:{lease:publicLease(current)}});return
   }
   throw Error('Recorder lifecycle must not call providers, chat, runs or files: '+request.method()+' '+url.pathname)
  })
  await page.addInitScript(({audioBytes})=>{
   const state=window.__manualMedia={streams:[],recorders:[],pending:[],hold:false}
   function stream(){const track={readyState:'live',enabled:true,stop(){this.readyState='ended'}};const value={getTracks:()=>[track],getAudioTracks:()=>[track]};state.streams.push(value);return value}
   Object.defineProperty(navigator,'mediaDevices',{configurable:true,value:{getUserMedia:()=>state.hold?new Promise((resolve,reject)=>state.pending.push({resolve:()=>resolve(stream()),reject:()=>reject(new DOMException('Synthetic old permission rejection','NotAllowedError'))})):Promise.resolve(stream())}})
   class Recorder{
    static isTypeSupported(){return true}
    constructor(selected){this.stream=selected;this.state='inactive';this.mimeType='audio/wav';state.recorders.push(this)}
    start(){this.state='recording'}
    stop(){if(this.state!=='recording')throw Error('Recorder stopped twice');this.state='inactive'}
    emitStop(){this.ondataavailable?.({data:new Blob([new Uint8Array(audioBytes)],{type:'audio/wav'})});this.onstop?.()}
    emitError(){this.onerror?.({error:new Error('Synthetic old recorder error')})}
   }
   window.MediaRecorder=Recorder
  },{audioBytes:[...wav()]})
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}`,{waitUntil:'networkidle'})
  const panel=page.getByRole('region',{name:'语音和图片操作'}),start=panel.getByRole('button',{name:'开始录音',exact:true}),stop=panel.getByRole('button',{name:'结束录音',exact:true}),toggle=panel.getByRole('button',{name:'语音 / 图片',exact:true})
  await toggle.click()
  const flags=async value=>{await page.evaluate(value=>window.__mediaFlags(previous=>({...previous,...value})),value)}
  const settled=()=>page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
  const released=()=>page.waitForFunction(async()=>{const value=await fetch('/api/runtime/voice-lease').then(response=>response.json());return value.lease?.status==='released'})
  async function begin(){await page.waitForFunction(()=>{const button=[...document.querySelectorAll('button')].find(value=>value.textContent==='开始录音');return button&&!button.disabled&&!button.closest('fieldset').disabled});await start.click();await page.waitForFunction(()=>window.__manualMedia.recorders.at(-1)?.state==='recording');assert.equal(await stop.isEnabled(),true);assert.equal(current.status,'active');return{generation:current.generation,recorder:await page.evaluate(()=>window.__manualMedia.recorders.length-1),stream:await page.evaluate(()=>window.__manualMedia.streams.length-1)}}
  async function stopped(capture){await released();assert.equal(await page.evaluate(index=>window.__manualMedia.streams[index].getTracks()[0].readyState,capture.stream),'ended','lifecycle release cannot wait for delayed onstop');assert.equal(await page.evaluate(index=>window.__manualMedia.recorders[index].state,capture.recorder),'inactive')}
  async function preserved(capture){await settled();assert.equal(current.generation,capture.generation);assert.equal(current.status,'active');assert.equal(await page.evaluate(index=>window.__manualMedia.streams[index].getTracks()[0].readyState,capture.stream),'live');assert.equal(await stop.isEnabled(),true);assert.equal(await panel.getByRole('alert').count(),0,'old error must not replace current recording state')}

  const disabled=await begin();await flags({disabled:true});await stopped(disabled)
  await flags({disabled:false});const hidden=await begin();await flags({visible:false});await stopped(hidden)
  await flags({visible:true});const replacement=await begin()
  await page.evaluate(index=>{window.__manualMedia.recorders[index].emitError();window.__manualMedia.recorders[index].emitStop()},disabled.recorder);await preserved(replacement)
  await page.evaluate(index=>window.__manualMedia.recorders[index].emitError(),hidden.recorder);await preserved(replacement)
  const header=panel.getByRole('button',{name:'录音中 · 语音 / 图片',exact:true});await header.click();await stopped(replacement);await toggle.click()

  await page.evaluate(()=>{window.__manualMedia.hold=true});await start.click();await page.waitForFunction(()=>window.__manualMedia.pending.length===1);const pendingGeneration=current.generation
  await flags({visible:false});await released();assert.equal(current.generation,pendingGeneration)
  await page.evaluate(()=>{window.__manualMedia.hold=false});await flags({visible:true});const afterPermission=await begin()
  await page.evaluate(()=>window.__manualMedia.pending[0].reject());await preserved(afterPermission)
  assert.equal(requests.filter(value=>value.action==='release'&&value.generation===afterPermission.generation).length,0,'late permission rejection cannot revoke the new generation')

  await flags({threadId:'manual-recorder-b'});await stopped(afterPermission);const scoped=await begin();assert.equal(current.thread_id,'manual-recorder-b')
  await stop.click();await page.evaluate(index=>window.__manualMedia.recorders[index].emitStop(),scoped.recorder);await released();await panel.getByLabel('录音预览',{exact:true}).waitFor();await page.waitForFunction(()=>document.querySelector('[aria-label="录音预览"]')?.duration>0);assert.equal(await panel.getByRole('button',{name:'调用服务转写',exact:true}).isEnabled(),true,'normal stop retains playable audio for explicit transcription')
  const unmounted=await begin();await flags({mounted:false});await stopped(unmounted)
  assert.equal(await page.evaluate(()=>window.__manualMedia.streams.every(value=>value.getTracks().every(track=>track.readyState==='ended'))),true);assert.deepEqual(errors,[])
 }finally{await page?.close();await server?.close();fs.rmSync(temp,{recursive:true,force:true})}
}
;(async()=>{
 const base=process.env.TEST_BASE_URL;if(!base)throw Error('Use isolated run.cjs')
 const calls=[],held=[];let png=''
 const server=createServer((request,response)=>{let chunks=[];request.on('data',c=>chunks.push(c));request.on('end',()=>{const bytes=Buffer.concat(chunks);calls.push({url:request.url,bytes,authorization:request.headers.authorization});if(request.url.endsWith('/speech')){const value=JSON.parse(bytes);if(value.input==='HOLD'){held.push(response);return};response.writeHead(200,{'content-type':'audio/wav'});response.end(wav())}else if(request.url.endsWith('/transcriptions')){response.setHeader('content-type','application/json');response.end(JSON.stringify({text:'合成录音转写 fixture 中文'}))}else{response.setHeader('content-type','application/json');response.end(JSON.stringify({data:[{b64_json:png}],usage:{output_tokens:7}}))}})})
 server.listen(0,'127.0.0.1');await once(server,'listening')
 const ownBase=`http://127.0.0.1:${server.address().port}/v1`
 const previous=await fetch(base+'/api/runtime/media-settings').then(r=>r.json())
 const set=async body=>{const response=await fetch(base+'/api/runtime/media-settings',{method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify(body)});assert.equal(response.status,200,await response.text())}
 await set({base_url:ownBase,api_key:'fixture-media-key',transcription_enabled:true,speech_enabled:true,image_generation_enabled:true,image_edit_enabled:true,transcription_model:'fixture-transcribe',speech_model:'fixture-speech',image_model:'fixture-image',voice:'fixture'})
 const browser=await chromium.launch({headless:true,...(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{})})
 try{
  const page=await browser.newPage({viewport:{width:1440,height:1000}}),errors=[];page.on('pageerror',error=>errors.push(String(error)))
  await page.addInitScript(()=>{if(navigator.mediaDevices)navigator.mediaDevices.getUserMedia=()=>{throw Error('Physical microphone must never be opened by this test')}})
  await page.goto(base,{waitUntil:'networkidle'});await page.getByLabel('描述你想完成的任务').fill('创建媒体 fixture 聊天');await page.getByRole('button',{name:'发送任务',exact:true}).click();await page.getByText('固定模型：任务已处理。',{exact:true}).waitFor()
  png=await page.evaluate(()=>{const canvas=document.createElement('canvas');canvas.width=32;canvas.height=32;const context=canvas.getContext('2d');context.fillStyle='#2855aa';context.fillRect(0,0,32,32);return canvas.toDataURL('image/png').split(',')[1]})
  const panel=page.getByRole('region',{name:'语音和图片操作'});await openUtility(page,'语音与图片')
  const transcribe=panel.getByRole('button',{name:'调用服务转写',exact:true});await panel.getByLabel('选择录音').setInputFiles({name:'fixture.wav',mimeType:'audio/wav',buffer:wav()});await panel.getByText('0.1 秒',{exact:true}).waitFor();assert.equal(calls.length,0,'opening and choosing local media must not call the provider')
  await transcribe.click();await panel.getByText('合成录音转写 fixture 中文',{exact:true}).waitFor();await panel.getByRole('button',{name:'加入输入框',exact:true}).click();await page.waitForFunction(()=>document.querySelector('[aria-label="描述你想完成的任务"]').value.includes('合成录音转写 fixture 中文'))
  assert.ok(calls[0].bytes.includes(Buffer.from('RIFF')));assert.match(calls[0].bytes.toString('latin1'),/filename="recording.wav"/);assert.equal(calls[0].authorization,'Bearer fixture-media-key')
  await panel.getByLabel('朗读文字').fill('fixture audio');await panel.getByRole('button',{name:'调用服务生成语音',exact:true}).click();const output=panel.getByLabel('AI生成的语音');await output.waitFor();await page.waitForFunction(()=>document.querySelector('[aria-label="AI生成的语音"]')?.duration>0);assert.equal(await output.evaluate(element=>element.autoplay),false)
  await panel.getByLabel('图片描述').fill('fixture image pixels');await panel.getByRole('button',{name:'调用服务生成图片',exact:true}).click();await panel.getByRole('button',{name:'图片加入聊天',exact:true}).waitFor();await panel.getByRole('button',{name:'图片加入聊天',exact:true}).click();await page.locator('.composer .attachment-chip').first().waitFor()
  await panel.getByLabel('选择编辑图片').setInputFiles({name:'edit-fixture.png',mimeType:'image/png',buffer:Buffer.from(png,'base64')});await panel.getByRole('button',{name:'预览附件 edit-fixture.png',exact:true}).waitFor();await panel.getByRole('button',{name:'调用服务编辑图片',exact:true}).click();await panel.getByText('edit · completed',{exact:true}).waitFor({state:'attached'})
  const edits=calls.find(call=>call.url.endsWith('/images/edits'));assert.ok(edits);assert.match(edits.bytes.toString('latin1'),/name="image"; filename="edit-fixture.png"/)
  const count=calls.length;await page.reload({waitUntil:'domcontentloaded'});await openUtility(page,'语音与图片');await page.getByText('edit · completed',{exact:true}).waitFor({state:'attached'});assert.equal(calls.length,count,'refresh must only read receipts')
  const current=page.getByRole('region',{name:'语音和图片操作'});await current.getByLabel('朗读文字').fill('HOLD');await current.getByRole('button',{name:'调用服务生成语音',exact:true}).click();for(let attempt=0;attempt<100&&!held.length;attempt++)await new Promise(resolve=>setTimeout(resolve,10));assert.equal(held.length,1,'synthetic provider must have received the cancellable request');await current.getByRole('button',{name:'停止媒体请求',exact:true}).click();await current.getByText('speech · unknown',{exact:true}).waitFor({state:'attached'});const afterCancel=calls.length;await new Promise(r=>setTimeout(r,300));assert.equal(calls.length,afterCancel)
  await page.setViewportSize({width:430,height:920});assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+2),false);assert.deepEqual(errors,[])
  await recorderLifecycle(browser)
  console.log('PASS: explicit synthetic transcription/speech/image generation/edit, real attachments, no physical microphone, provider credentials, refresh receipts, cancellation/mobile width; real MediaPanel disabled/hidden/collapse/scope/unmount cleanup, stale recorder/permission isolation and normal audio retention')
 }finally{await browser.close();held.forEach(response=>response.destroy());server.close();await set({...previous,api_key:'',transcription_enabled:false,speech_enabled:false,image_generation_enabled:false,image_edit_enabled:false})}
})().catch(error=>{console.error(error);process.exitCode=1})
