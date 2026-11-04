const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path'),crypto=require('node:crypto'),{EventEmitter}=require('node:events')
const {ThreadWorkspaceTargets}=require('../src/thread-workspace.cjs')
function fixture(){
 const temp=fs.mkdtempSync(path.join(os.tmpdir(),'nexus-workspace-target-')),unresolved=path.join(temp,'space ; $(not-a-command)');fs.mkdirSync(unresolved);const root=fs.realpathSync(unresolved),calls=[],prepared=[],fingerprint='a'.repeat(64);let settings
 const options={read:()=>settings,save:value=>{settings=value},platform:'darwin',prepare:async request=>{prepared.push(request);return{project_id:request.project_id,thread_id:request.thread_id,root,project_fingerprint:fingerprint,path:root,relative_path:'.',directory:true,location:{line:1,column:1},remote:false}},spawnProcess:(command,args,options)=>{calls.push({command,args,options});const child=new EventEmitter();child.pid=123;process.nextTick(()=>{child.emit('spawn');child.emit('exit',0,null)});return child}}
 const targets=new ThreadWorkspaceTargets(options),request={project_id:'project',thread_id:'thread',expected_root:root,expected_project_fingerprint:fingerprint,target:'finder',operation_id:crypto.randomUUID()};return{temp,root,calls,prepared,options,targets,request,get saved(){return settings},set saved(value){settings=value},cleanup(){fs.rmSync(temp,{recursive:true,force:true})}}
}
test('fixed Finder/Terminal targets verify actual directory identity and use argv without a shell',async()=>{
 const f=fixture();try{
  await f.targets.open(f.request);await f.targets.open({...f.request,target:'terminal',operation_id:crypto.randomUUID()});assert.equal(f.calls.length,2);assert.equal(f.calls[0].command,fs.realpathSync('/usr/bin/open'));assert.deepEqual(f.calls[0].args,[f.root]);assert.deepEqual(f.calls[1].args,['-a','Terminal',f.root]);assert.ok(f.calls.every(call=>call.options.shell===false&&call.options.cwd===f.root));assert.ok(f.prepared.every(r=>r.path==='.'&&r.line===1&&r.column===1&&r.expected_root===f.root&&r.expected_project_fingerprint==='a'.repeat(64)));assert.deepEqual(f.saved.preferences.handlers.map(h=>h.id),['finder','terminal'])
 }finally{f.cleanup()}
})
test('same operation ID never opens twice across retries/restarts and cannot switch target',async()=>{
 const f=fixture();try{
  await f.targets.open(f.request);await f.targets.open(f.request);assert.equal(f.calls.length,1);await assert.rejects(f.targets.open({...f.request,target:'terminal'}),/其他请求/);const restarted=new ThreadWorkspaceTargets(f.options);await restarted.open(f.request);assert.equal(f.calls.length,1)
  f.saved={...f.saved,receipts:f.saved.receipts.map(row=>({...row,status:'starting'}))};assert.equal(restarted.operation({action:'inspect',operation_id:f.request.operation_id}).status,'unknown');assert.equal((await restarted.open(f.request)).status,'unknown');assert.equal(f.calls.length,1);assert.throws(()=>restarted.operation({action:'resolve',operation_id:f.request.operation_id}),/核对/);restarted.operation({action:'resolve',operation_id:f.request.operation_id,reviewed:true});assert.equal((await restarted.open(f.request)).status,'resolved');assert.equal(f.calls.length,1)
 }finally{f.cleanup()}
})
test('fixed command selection rejects arbitrary paths/targets/remote fields and stale scope before any spawn',async()=>{
 const f=fixture();try{
  for(const extra of [{target:'shell'},{path:'/etc/passwd'},{command:'/bin/sh'},{remote:{}},{expected_root:'relative'},{expected_project_fingerprint:'bad'},{thread_id:'../other'}])assert.throws(()=>f.targets.open({...f.request,...extra}),/无效/)
  await assert.rejects(f.targets.open({...f.request,expected_root:f.temp}),/已变化|不一致/);await assert.rejects(f.targets.open({...f.request,expected_project_fingerprint:'b'.repeat(64)}),/已变化|不一致/);assert.equal(f.calls.length,0);const other=new ThreadWorkspaceTargets({...f.options,platform:'win32'});assert.throws(()=>other.open(f.request),/macOS/)
 }finally{f.cleanup()}
})
test('saved custom command tampering cannot replace fixed system target or migrate other editor settings',async()=>{
 const f=fixture();try{f.saved={...f.saved,preferences:{handlers:[{id:'finder',command:'/bin/sh',args:['-c','bad']}],projects:{},preferred:'finder'}};const restarted=new ThreadWorkspaceTargets(f.options);await restarted.open(f.request);assert.equal(f.calls[0].command,fs.realpathSync('/usr/bin/open'));assert.deepEqual(f.calls[0].args,[f.root]);assert.throws(()=>restarted.operation({action:'inspect',operation_id:'bad'}),/无效/);assert.throws(()=>restarted.operation({action:'clear-history'}),/核对/)}finally{f.cleanup()}
})
