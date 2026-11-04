// Pure lifecycle with injected audio/provider/run fixtures; never opens devices.
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),{execFileSync}=require('node:child_process'),assert=require('node:assert/strict'),test=require('node:test')
function load(name){const output=fs.mkdtempSync(path.join(os.tmpdir(),'voice-controller-test-'));try{execFileSync(path.resolve(__dirname,'../node_modules/.bin/tsc'),['--ignoreConfig','--target','es2022','--module','commonjs','--skipLibCheck','--outDir',output,path.resolve(__dirname,'../src/lib/'+name+'.ts')]);const emitted=fs.readdirSync(output,{recursive:true}).find(file=>path.basename(file)===name+'.js');assert.ok(emitted,'focused TypeScript emit missing');return require(path.join(output,emitted))}finally{fs.rmSync(output,{recursive:true,force:true})}}
const {SegmentedVoiceSession}=load('voice-session'),scope={projectId:'project-a',threadId:'chat-a',root:'/synthetic'}
const tick=()=>new Promise(resolve=>setImmediate(resolve)),until=async check=>{for(let n=0;n<100&&!check();n++)await tick();assert.ok(check(),'fixture transition missing')}
function fixture(overrides={}){let serial=0,callbacks,closed=0;const calls=[],recoveries=[],states=[];const env={id:()=>`id-${++serial}`,now:()=>100000,delay:async()=>tick(),microphone:async cb=>{callbacks=cb;return {close:()=>closed++,commit:()=>{}}},transcribe:async(s,id)=>{calls.push(['transcribe',s,id]);return {id,status:'completed',result:{text:'synthetic voice'}}},speak:async(s,id,text)=>{calls.push(['speech',s,id,text]);return {id,status:'completed',result:{data:'synthetic-audio'}}},cancelMedia:async(s,id)=>{calls.push(['cancel-media',s,id]);return {id,status:'unknown'}},turn:async request=>{calls.push(['turn',request]);return {runId:'run-'+serial}},cancelTurn:async(s,id)=>{calls.push(['cancel-run',s,id])},readRun:async(s,id)=>({id,thread_id:s.threadId,request:{workspace_id:s.projectId},status:'completed',result:'fixture answer'}),play:async(data,signal)=>{calls.push(['play',data,signal])},persist:async data=>recoveries.push(data),...overrides};const session=new SegmentedVoiceSession(scope,env,state=>states.push(state));return {session,env,calls,recoveries,states,get callbacks(){return callbacks},get closed(){return closed}}}
test('segmented loop persists before original-chat turn, scopes screen once and never repeats POST on GET reconnect',async()=>{
 let reads=0;const f=fixture({readRun:async(s,id)=>{if(++reads<3)throw Error('offline');return {id,thread_id:s.threadId,request:{workspace_id:s.projectId},status:'completed',result:'fixture answer'}}});await f.session.start();assert.equal(f.session.state.phase,'listening');assert.equal(f.calls.length,0)
 const screen={projectId:scope.projectId,threadId:scope.threadId,attachment:{id:'screen'},source:{app_id:'fixture.app',window_id:1,revision:'frame',observed_at:new Date(99000).toISOString(),expires_at:new Date(129000).toISOString()}};f.session.addScreen(screen)
 await f.session.utterance(new Blob(['synthetic']),0.2);assert.equal(f.session.state.phase,'listening');assert.equal(f.calls.filter(c=>c[0]==='transcribe').length,1);assert.equal(f.calls.filter(c=>c[0]==='speech').length,1);const sent=f.calls.find(c=>c[0]==='turn')[1];assert.equal(sent.threadId,scope.threadId);assert.equal(sent.projectId,scope.projectId);assert.deepEqual(sent.attachments,[{id:'screen'}]);assert.match(sent.text,/fixture.app/);assert.equal(f.recoveries[0].status,'transcribed');assert.equal(f.recoveries.at(-1).status,'completed');assert.ok(f.states.some(s=>s.phase==='reconnecting'));assert.equal(f.session.state.screen,undefined);await f.session.stop();assert.ok(f.closed>0)
})
test('playback barge-in cancels only local playback, permits new utterance, no provider replay',async()=>{
 let hold=true;const f=fixture({play:async(data,signal)=>{f.calls.push(['play',data,signal]);if(hold)await new Promise((resolve,reject)=>signal.addEventListener('abort',()=>reject(Error('aborted')),{once:true}))}});await f.session.start();const first=f.session.utterance(new Blob(['one']),0.2);await until(()=>f.session.state.phase==='playing');hold=false;f.callbacks.speech();await first;assert.equal(f.session.state.phase,'listening');await f.session.utterance(new Blob(['two']),0.2);assert.equal(f.calls.filter(c=>c[0]==='turn').length,2);assert.equal(f.calls.filter(c=>c[0]==='cancel-run').length,0);assert.equal(new Set(f.calls.filter(c=>c[0]==='transcribe').map(c=>c[2])).size,2);await f.session.stop()
})
test('stop/cancel uncertain transcription closes microphone and never automatically replays after restart',async()=>{
 const f=fixture({transcribe:async(s,id,blob,duration,signal)=>{f.calls.push(['transcribe',s,id]);return new Promise((resolve,reject)=>signal.addEventListener('abort',()=>reject(Error('aborted')),{once:true}))}});await f.session.start();const pending=f.session.utterance(new Blob(['one']),0.2);await until(()=>f.session.state.phase==='transcribing');await f.session.stop();await pending;assert.equal(f.session.state.phase,'unknown');assert.ok(f.closed>0);assert.equal(f.calls.filter(c=>c[0]==='turn').length,0);await assert.rejects(()=>f.session.start(),/核对/);assert.equal(f.calls.filter(c=>c[0]==='transcribe').length,1)
})
test('permission failure, scope/TTL rejection and uncertain model effects never continue speaking or sending',async()=>{
 const denied=fixture({microphone:async()=>{throw Error('NotAllowedError')}});await denied.session.start();assert.equal(denied.session.state.phase,'failed');assert.equal(denied.calls.length,0)
 const f=fixture({readRun:async(s,id)=>({id,thread_id:s.threadId,request:{workspace_id:s.projectId},status:'cancelled',runtime_snapshot:{progress:{unknown:['run_command:fixture']}}})});await f.session.start();const screen={projectId:'foreign',threadId:'foreign',attachment:{id:'screen'},source:{app_id:'fixture.app',window_id:1,revision:'r',observed_at:new Date(90000).toISOString(),expires_at:new Date(120000).toISOString()}};assert.throws(()=>f.session.addScreen(screen),/同一聊天/);assert.throws(()=>f.session.addScreen({...screen,projectId:scope.projectId,threadId:scope.threadId,source:{...screen.source,observed_at:new Date(60000).toISOString(),expires_at:new Date(90000).toISOString()}}),/过期/);await f.session.utterance(new Blob(['one']),0.2);assert.equal(f.session.state.phase,'unknown');assert.equal(f.calls.filter(c=>c[0]==='speech').length,0);assert.equal(f.calls.filter(c=>c[0]==='turn').length,1)
})
test('in-flight original model turn barge-in cancels the exact bound run before continuing',async()=>{
 let cancelled=false;const f=fixture({readRun:async(s,id)=>({id,thread_id:s.threadId,request:{workspace_id:s.projectId},status:cancelled?'cancelled':'running'}),cancelTurn:async(s,id)=>{f.calls.push(['cancel-run',s,id]);cancelled=true}});await f.session.start();const pending=f.session.utterance(new Blob(['one']),0.2);await until(()=>!!f.session.state.runId);await f.session.interrupt();await pending;assert.equal(f.session.state.phase,'listening');assert.deepEqual(f.calls.find(c=>c[0]==='cancel-run').slice(1),[scope,'run-1']);await f.session.stop()
})
test('late submission and persistence failures cannot fall into a different chat or consume TTS',async()=>{
 let accept;const f=fixture({turn:request=>new Promise(resolve=>{f.calls.push(['turn',request]);accept=resolve})});await f.session.start();const pending=f.session.utterance(new Blob(['one']),0.2);await until(()=>!!accept);await f.session.stop();accept({runId:'late-original'});await pending;assert.equal(f.session.state.phase,'unknown');assert.equal(f.calls.filter(c=>c[0]==='speech').length,0);assert.equal(f.calls.find(c=>c[0]==='turn')[1].signal.aborted,true)
 const broken=fixture({persist:async()=>{throw Error('draft conflict')}});await broken.session.start();await broken.session.utterance(new Blob(['one']),0.2);assert.equal(broken.calls.filter(c=>c[0]==='turn').length,0);assert.equal(broken.session.state.phase,'failed')
})
test('single-post voice stream refuses network/empty-receipt replay and scoped receipt recovery cancels only matching run',async()=>{
 const {streamGraphRun}=load('stream'),{recoverVoiceSubmission}=load('voice-submit'),original=global.fetch;let posts=0
 try{
  global.fetch=async()=>{posts++;throw Error('response lost')};await assert.rejects(()=>streamGraphRun('voice','chat-a','workspace-write',false,'native',()=>{},undefined,undefined,undefined,undefined,undefined,[],{clientRequestId:'voice-one',singlePost:true}),/禁止自动重发/);assert.equal(posts,1)
  posts=0;global.fetch=async()=>{posts++;return new Response('')};await assert.rejects(()=>streamGraphRun('voice','chat-a','workspace-write',false,'native',()=>{},undefined,undefined,undefined,undefined,undefined,[],{clientRequestId:'voice-two',singlePost:true}),/禁止自动重发/);assert.equal(posts,1)
  const cancelled=[];global.fetch=async(url,init)=>{if(init?.method==='POST'){cancelled.push(url);return Response.json({ok:true})}return Response.json({runs:[{id:'foreign',thread_id:'other-chat',request:{workspace_id:scope.projectId,client_request_id:'voice-three'},status:'running'},{id:'bound',thread_id:scope.threadId,request:{workspace_id:scope.projectId,client_request_id:'voice-three'},status:'running'}]})};assert.equal(await recoverVoiceSubmission(scope,'voice-three',1000),'bound');assert.deepEqual(cancelled,['/api/runs/bound/cancel'])
 }finally{global.fetch=original}
})
test('long Unicode assistant output stays complete in chat while speech respects byte limit',async()=>{
 const answer='中文回答🙂'.repeat(1000),f=fixture({readRun:async(s,id)=>({id,thread_id:s.threadId,request:{workspace_id:s.projectId},status:'completed',result:answer})});await f.session.start();await f.session.utterance(new Blob(['one']),0.2);const spoken=f.calls.find(call=>call[0]==='speech')[3];assert.ok(Buffer.byteLength(spoken)<=4000);assert.ok(answer.startsWith(spoken));assert.equal(f.session.state.answer,answer);await f.session.stop()
})
test('voice turn submits to its frozen chat independently of the visible UI and preserves the permission ceiling',async()=>{
 const {submitScopedVoiceTurn}=load('voice-submit'),original=global.fetch,posts=[],controller=new AbortController()
 try{
  global.fetch=async(url,init)=>{
   if(url==='/api/threads/'+scope.threadId)return Response.json({thread:{id:scope.threadId,workspace_id:scope.projectId,isolation:'shared'},run_options:{permission_mode:'full-access',model:'fixture-small'}})
   if(url.includes('/dev/drafts/editor'))return Response.json({root:scope.root,data:[]})
   if(url.includes('/dev/drafts/artifact'))return Response.json({root:scope.root,drafts:[]})
   if(url.includes('/dev/media?'))return Response.json({root:scope.root})
   if(url==='/api/runs/stream'){posts.push(JSON.parse(init.body));return new Response('',{headers:{'x-workbench-run-id':'frozen-run'}})}
   if(url==='/api/runs/frozen-run')return Response.json({id:'frozen-run',thread_id:scope.threadId,status:'running',request:{workspace_id:scope.projectId,client_request_id:'frozen-one'}})
   throw Error('unexpected '+url)
  }
  const result=await submitScopedVoiceTurn({...scope,expectedRoot:scope.root,text:'继续原聊天',attachments:[],signal:controller.signal,clientRequestId:'frozen-one'},'workspace-write','native')
  assert.equal(result.runId,'frozen-run');assert.equal(posts.length,1);assert.equal(posts[0].thread_id,scope.threadId);assert.equal(posts[0].workspace_id,scope.projectId);assert.equal(posts[0].permission_mode,'workspace-write');assert.equal(posts[0].full_access_approved,false);assert.equal(posts[0].model,'fixture-small');assert.equal(posts[0].expected_workspace,scope.root)
  global.fetch=async(url)=>url.includes('/dev/drafts/editor')?Response.json({root:scope.root,data:[{content:'changed',saved:'saved'}]}):url.includes('/dev/drafts/artifact')?Response.json({root:scope.root,drafts:[]}):Response.json({thread:{workspace_id:scope.projectId},run_options:{}})
  await assert.rejects(()=>submitScopedVoiceTurn({...scope,text:'draft conflict',attachments:[],signal:controller.signal,clientRequestId:'frozen-two'},'read-only','native'),/未保存/)
  global.fetch=async(url)=>url.includes('/dev/drafts/editor')?Response.json({root:scope.root,data:[]}):url.includes('/dev/drafts/artifact')?Response.json({root:scope.root,drafts:[]}):url.includes('/dev/media?')?Response.json({root:'/changed-after-review'}):Response.json({thread:{workspace_id:scope.projectId},run_options:{}})
  await assert.rejects(()=>submitScopedVoiceTurn({...scope,expectedRoot:scope.root,text:'scope changed',attachments:[],signal:controller.signal,clientRequestId:'frozen-three'},'read-only','native'),/目录或项目授权与审核时不一致/)
  assert.equal(posts.length,1)
 }finally{global.fetch=original}
})
test('denied autoplay can resume cached WAV without a new synthesis or chat request',async()=>{
 let attempts=0;const f=fixture({play:async()=>{if(++attempts===1)throw Error('NotAllowedError')}});await f.session.start();await f.session.utterance(new Blob(['one']),0.2);assert.equal(f.session.state.phase,'interrupted');assert.equal(f.session.state.playbackPending,true);await f.session.resumePlayback();assert.equal(f.session.state.phase,'listening');assert.equal(attempts,2);assert.equal(f.calls.filter(call=>call[0]==='speech').length,1);assert.equal(f.calls.filter(call=>call[0]==='turn').length,1);await f.session.stop()
})
test('screen expiry during transcription cannot silently attach an old app frame to the next model turn',async()=>{
 let now=100000;const f=fixture({now:()=>now,transcribe:async(s,id)=>{now=130001;return {id,status:'completed',result:{text:'new utterance'}}}});await f.session.start();f.session.addScreen({projectId:scope.projectId,threadId:scope.threadId,attachment:{id:'screen'},source:{app_id:'fixture.app',window_id:1,revision:'frame',observed_at:new Date(99000).toISOString(),expires_at:new Date(129000).toISOString()}});await f.session.utterance(new Blob(['one']),0.2);assert.deepEqual(f.calls.find(call=>call[0]==='turn')[1].attachments,[]);assert.equal(f.session.state.screen,undefined);await f.session.stop()
})
test('late microphone grant after scope disposal releases tracks without a recording or service call',async()=>{
 let grant,closed=0;const f=fixture({microphone:()=>new Promise(resolve=>grant=resolve)});const pending=f.session.start();await until(()=>!!grant);await f.session.stop();grant({close:()=>closed++,commit:()=>{}});await pending;assert.equal(closed,1);assert.equal(f.session.state.active,false);assert.equal(f.calls.length,0)
})
test('reviewed project authority and permission ceiling survive voice submission while stale grants and rich drafts block it',async()=>{
 const {submitScopedVoiceTurn}=load('voice-submit'),original=global.fetch,posts=[],fingerprint='e'.repeat(64),signal=new AbortController().signal;let current=fingerprint,dirty=false
 try{
  global.fetch=async(url,init)=>{
   if(url==='/api/threads/'+scope.threadId)return Response.json({thread:{id:scope.threadId,workspace_id:scope.projectId,isolation:'shared'},run_options:{permission_mode:'workspace-write',expected_project_fingerprint:'old-unrelated-fence'}})
   if(url.includes('/dev/drafts/editor'))return Response.json({root:scope.root,data:[]})
   if(url.includes('/dev/drafts/artifact'))return Response.json({root:scope.root,drafts:dirty?[{path:'reviewed.pptx',dirty:true}]:[]})
   if(url.includes('/dev/media?'))return Response.json({root:scope.root,project_fingerprint:current})
   if(url==='/api/runs/stream'){posts.push(JSON.parse(init.body));return new Response('',{headers:{'x-workbench-run-id':'reviewed-run'}})}
   if(url==='/api/runs/reviewed-run')return Response.json({id:'reviewed-run',thread_id:scope.threadId,status:'completed',request:{workspace_id:scope.projectId,client_request_id:posts.at(-1).client_request_id}})
   throw Error('unexpected '+url)
  }
  const request={...scope,expectedRoot:scope.root,expectedProjectFingerprint:fingerprint,permissionCeiling:'read-only',text:'reviewed voice',attachments:[],signal,clientRequestId:'project-reviewed'}
  await submitScopedVoiceTurn(request,'workspace-write','native');assert.equal(posts.length,1);assert.equal(posts[0].expected_project_fingerprint,fingerprint);assert.equal(posts[0].permission_mode,'read-only');assert.equal(posts[0].full_access_approved,false)
  current='f'.repeat(64);await assert.rejects(()=>submitScopedVoiceTurn({...request,clientRequestId:'changed-grants'},'workspace-write','native'),/项目授权与审核时不一致/);assert.equal(posts.length,1)
  current=fingerprint;dirty=true;await assert.rejects(()=>submitScopedVoiceTurn({...request,clientRequestId:'rich-draft'},'workspace-write','native'),/富产物草稿/);assert.equal(posts.length,1)
 }finally{global.fetch=original}
})
test('ordinary typed run never inherits one-shot root or project authority fences from returned defaults',async()=>{
 const {streamGraphRun}=load('stream'),original=global.fetch;let sent
 try{global.fetch=async(url,init)=>{assert.equal(url,'/api/runs/stream');sent=JSON.parse(init.body);return new Response(JSON.stringify({kind:'run_complete',run_id:'ordinary-run',seq:1})+'\n',{headers:{'x-workbench-run-id':'ordinary-run'}})}
  await streamGraphRun('ordinary','chat-a','workspace-write',false,'native',()=>{},undefined,{workspace_id:'p',expected_workspace:'/old-reviewed-root',expected_project_fingerprint:'a'.repeat(64)})
  assert.ok(sent);assert.equal(sent.expected_workspace,undefined);assert.equal(sent.expected_project_fingerprint,undefined)
 }finally{global.fetch=original}
})
test('microphone mute reaches capture control and rejects late utterances without releasing the active session',async()=>{
 const muted=[];let commits=0
 const f=fixture({microphone:async()=>({close(){},commit(){commits++},setMuted:value=>muted.push(value)})})
 await f.session.start();f.session.toggleMicrophoneMute();assert.equal(f.session.state.microphoneMuted,true);assert.deepEqual(muted,[false,true]);f.session.commit();await f.session.utterance(new Blob(['late capture']),0.2);assert.equal(commits,0);assert.equal(f.calls.length,0);assert.equal(f.session.state.active,true)
 f.session.toggleMicrophoneMute();f.session.commit();assert.equal(commits,1);assert.equal(f.session.state.microphoneMuted,false);await f.session.utterance(new Blob(['new capture']),0.2);assert.equal(f.calls.filter(item=>item[0]==='turn').length,1);await f.session.stop()
})
test('speaker mute keeps the original turn and durable result but omits new speech generation until unmuted',async()=>{
 const output=[];const f=fixture({setSpeakerMuted:value=>output.push(value)})
 await f.session.start();f.session.toggleSpeakerMute();await f.session.utterance(new Blob(['muted answer']),0.2);assert.equal(f.session.state.speakerMuted,true);assert.equal(f.calls.filter(item=>item[0]==='turn').length,1);assert.equal(f.calls.filter(item=>item[0]==='speech'||item[0]==='play').length,0);assert.equal(f.recoveries.at(-1).status,'completed');assert.equal(f.session.state.phase,'listening')
 f.session.toggleSpeakerMute();await f.session.utterance(new Blob(['spoken answer']),0.2);assert.equal(f.calls.filter(item=>item[0]==='turn').length,2);assert.equal(f.calls.filter(item=>item[0]==='speech').length,1);assert.deepEqual(output,[false,true,false]);await f.session.stop()
})
test('browser speaker control changes the actual current and next Audio element mute state without replay',async()=>{
 const {browserVoiceEnvironment}=load('voice-browser'),OriginalAudio=global.Audio,audios=[]
 class SyntheticAudio{muted=false;constructor(){audios.push(this)}play(){return Promise.resolve()}pause(){}removeAttribute(){}load(){}}
 global.Audio=SyntheticAudio
 try{
  const env=browserVoiceEnvironment(async()=>({runId:'unused'}),async()=>{},async()=>{}),controller=new AbortController(),first=env.play('YQ==',controller.signal);assert.equal(audios.length,1);assert.equal(audios[0].muted,false)
  env.setSpeakerMuted(true);assert.equal(audios[0].muted,true);env.setSpeakerMuted(false);assert.equal(audios[0].muted,false);audios[0].onended();await first
  env.setSpeakerMuted(true);const second=env.play('YQ==',controller.signal);assert.equal(audios.length,2);assert.equal(audios[1].muted,true);audios[1].onended();await second
 }finally{global.Audio=OriginalAudio}
})
