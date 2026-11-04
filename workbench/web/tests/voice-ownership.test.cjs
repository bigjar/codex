// Pure renderer ownership races. Real TS modules, injected host/React/timers;
// no browser, microphone, provider, wall-clock wait or production data.
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm'),crypto=require('node:crypto'),os=require('node:os'),{execFileSync}=require('node:child_process')

const emitted=fs.mkdtempSync(path.join(os.tmpdir(),'voice-ownership-test-'));execFileSync(path.resolve(__dirname,'../node_modules/.bin/tsc'),['--ignoreConfig','--target','es2022','--module','commonjs','--skipLibCheck','--noCheck','--outDir',emitted,path.resolve(__dirname,'../src/lib/voice-lease.ts'),path.resolve(__dirname,'../src/lib/voice-hub.ts')]);process.on('exit',()=>fs.rmSync(emitted,{recursive:true,force:true}));
function deferred(){let resolve;const promise=new Promise(done=>{resolve=done});return{promise,resolve}}
async function drain(){for(let n=0;n<20;n++)await Promise.resolve()}

function renderer(){
 const callbacks=new Map(),intervals=new Map(),flushers=new Map(),requests=[],cache=new Map()
 let serial=0,intervalSerial=0,current,stopCallback,failHeartbeat=false
 const copy=value=>JSON.parse(JSON.stringify(value)),publicLease=value=>{const result=copy(value);delete result.lease_token;return result}
 const response=(value,ok=true)=>({ok,json:async()=>copy(value)})
 const fetch=async(url,init)=>{
  assert.equal(url,'/api/runtime/voice-lease')
  if(!init?.body)return response({lease:current?publicLease(current):null})
  const body=JSON.parse(init.body);requests.push(copy(body))
  if(body.action==='acquire'){
   if(current&&current.status!=='released')return response({acquired:false,lease:publicLease(current)})
   current={status:'active',instance_id:body.instance_id,generation:'generation-'+(++serial),lease_token:'fixture-token-'+serial,project_id:body.project_id,thread_id:body.thread_id,root:body.root,project_fingerprint:body.expected_project_fingerprint,purpose:body.purpose||'voice',expires_at:'synthetic'}
   return response({acquired:true,lease:current})
  }
  if(body.action==='heartbeat'&&failHeartbeat)return response({detail:'synthetic connection loss'},false)
  for(const key of ['instance_id','generation','lease_token'])assert.equal(body[key],current[key],'fixture host rejects another lease generation')
  if(body.action==='release')current={...current,status:'released'}
  else assert.equal(body.action,'heartbeat')
  return response({lease:publicLease(current)})
 }
 const window={
  addEventListener:(name,fn)=>{callbacks.set(name,fn)},
  workbenchDesktop:{onVoiceStop:fn=>{stopCallback=fn;return()=>{stopCallback=undefined}},voiceLease:async()=>({registered:true})},
 }
 const context=vm.createContext({console,crypto:crypto.webcrypto,fetch,window,AbortSignal:{timeout:()=>({})},setInterval:fn=>{const id=++intervalSerial;intervals.set(id,fn);return id},clearInterval:id=>intervals.delete(id)})
 function load(name){
  if(cache.has(name))return cache.get(name).exports
  const file=path.resolve(__dirname,'../src/lib/'+name+'.ts'),module={exports:{}};cache.set(name,module)
  const output=fs.readdirSync(emitted,{recursive:true}).find(entry=>path.basename(entry)===name+'.js');assert.ok(output);const source=fs.readFileSync(path.join(emitted,output),'utf8')
  const localRequire=id=>{
   if(id==='react')return{useEffect:()=>{},useState:initial=>[initial,()=>{}]}
   if(id==='./drafts')return{registerDraftFlusher:(key,fn)=>{flushers.set(key,fn);return()=>flushers.delete(key)}}
   if(id==='./voice-session')return{VOICE_SCREEN_EVENT:'synthetic:voice-screen',announceVoiceScope:()=>{}}
   if(id==='./voice-lease')return load('voice-lease')
   throw Error('unexpected focused-module import '+id)
  }
  vm.runInContext('(function(require,module,exports){'+source+'\n})',context,{filename:file})(localRequire,module,module.exports)
  return module.exports
 }
 const lease=load('voice-lease')
 return{lease,hub:()=>load('voice-hub').voiceHub,requests,get current(){return current},set failHeartbeat(value){failHeartbeat=value},heartbeat(){assert.equal(intervals.size,1);[...intervals.values()][0]()},nativeStop(value){assert.ok(stopCallback);stopCallback(value)}}
}

const source={projectId:'fixture-project',threadId:'old-chat',root:'/synthetic/project',projectFingerprint:'a'.repeat(64)}
const target={...source,threadId:'new-chat'}

test('a delayed native owner stop cannot release a newly acquired dictation generation',async()=>{
 const f=renderer(),entered=deferred(),finish=deferred();let prior
 prior=await f.lease.acquireVoiceLease(source,async()=>{await f.lease.releaseVoiceLease('voice',prior.generation);entered.resolve();await finish.promise})
 f.nativeStop({instance_id:prior.instance_id,generation:prior.generation})
 await entered.promise
 const next=await f.lease.acquireVoiceLease({...target,threadId:''},async()=>{},'dictation')
 assert.notEqual(next.generation,prior.generation)
 finish.resolve();await drain()
 assert.equal(f.lease.voiceLeaseGeneration(),next.generation)
 assert.equal(f.lease.ownsVoiceLease(),true)
 assert.equal(f.current.purpose,'dictation');assert.equal(f.current.status,'active')
 assert.deepEqual(f.requests.filter(body=>body.action==='release').map(body=>body.generation),[prior.generation])
})

test('a retired heartbeat failure cannot release a newly acquired voice generation',async()=>{
 const f=renderer(),entered=deferred(),finish=deferred();let prior
 prior=await f.lease.acquireVoiceLease(source,async()=>{await f.lease.releaseVoiceLease('voice',prior.generation);entered.resolve();await finish.promise})
 f.failHeartbeat=true;f.heartbeat();await entered.promise
 f.failHeartbeat=false
 const next=await f.lease.acquireVoiceLease(target,async()=>{})
 finish.resolve();await drain()
 assert.equal(f.lease.voiceLeaseGeneration(),next.generation)
 assert.equal(f.current.purpose,'voice');assert.equal(f.current.status,'active')
 assert.equal(f.lease.ownsVoiceLease(),true)
 assert.deepEqual(f.requests.filter(body=>body.action==='release').map(body=>body.generation),[prior.generation])
})

test('finishing an older hub stop preserves the replacement session and its active lease',async()=>{
 const f=renderer(),hub=f.hub(),entered=deferred(),finish=deferred()
 const prior=await f.lease.acquireVoiceLease(source,async()=>hub.stop())
 const old={scope:source,state:{active:true,phase:'listening'},stop:async()=>{old.state={active:false,phase:'idle'};hub.changed();await f.lease.releaseVoiceLease('voice',prior.generation);entered.resolve();await finish.promise}}
 hub.attach(old)
 const stopping=hub.stop();await entered.promise
 const next=await f.lease.acquireVoiceLease(target,async()=>hub.stop())
 const replacement={scope:target,state:{active:true,phase:'listening'},stop:async()=>{replacement.state={active:false,phase:'idle'}}}
 hub.attach(replacement)
 finish.resolve();await stopping;await drain()
 assert.equal(hub.session,replacement)
 assert.equal(hub.session.state.active,true)
 assert.equal(f.lease.voiceLeaseGeneration(),next.generation)
 assert.equal(f.current.status,'active')
 assert.deepEqual(f.requests.filter(body=>body.action==='release').map(body=>body.generation),[prior.generation])
})
