const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),os=require('node:os'),crypto=require('node:crypto')
const {ExternalEditors,preferences,executable}=require('../src/external-editors.cjs')
const digest=value=>crypto.createHash('sha256').update(value).digest('hex')
function fixture(){
 const root=fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(),'nexus-editors-'))),program=path.join(root,'fixture editor.cjs'),out=path.join(root,'result.json'),file=path.join(root,'literal; no shell.txt')
 fs.writeFileSync(file,'fixture');fs.writeFileSync(program,'#!/usr/bin/env node\nconst fs=require("node:fs");let input="";process.stdin.on("data",b=>input+=b);process.stdin.on("end",()=>fs.writeFileSync(process.argv[2],JSON.stringify({args:process.argv.slice(3),input,key:process.env.OPENAI_API_KEY,token:process.env.WORKBENCH_DESKTOP_TOKEN,nodeOptions:process.env.NODE_OPTIONS})));\n');fs.chmodSync(program,0o755)
 let saved={preferences:{handlers:[{id:'fixture',label:'Fixture',command:program,args:[out],input:'path',supports_ssh:false}],preferred:'fixture',projects:{}},identities:{fixture:executable(program)},receipts:[]}
 const metadata=fs.statSync(file,{bigint:true}),target={project_id:'project',thread_id:'thread',root,project_fingerprint:'a'.repeat(64),path:file,relative_path:'literal; no shell.txt',remote:false,location:{line:7,column:3},identity:{device:String(metadata.dev),inode:String(metadata.ino)}}
 const options={read:()=>saved,save:value=>saved=value,prepare:async()=>target},manager=new ExternalEditors(options)
 const request={action:'open',operation_id:'operation-fixture-001',project_id:'project',thread_id:'thread',path:'literal; no shell.txt',line:7,column:3,expected_root:root,expected_project_fingerprint:target.project_fingerprint,launch_epoch:manager.configuration().launch_epoch}
 const wait=async()=>{for(let n=0;n<200;n++){if(fs.existsSync(out))return JSON.parse(fs.readFileSync(out,'utf8'));await new Promise(resolve=>setTimeout(resolve,10))}throw Error('real editor fixture did not receive input')}
 return{root,program,out,file,target,options,manager,request,wait,read:()=>saved,cleanup:()=>fs.rmSync(root,{recursive:true,force:true})}
}
test('actual editor argv keeps literal file names, never a shell, with location and no inherited provider authority',async()=>{
 const f=fixture(),old=process.env.OPENAI_API_KEY;process.env.OPENAI_API_KEY='synthetic-do-not-inherit'
 try{const result=await f.manager.open(f.request);assert.equal(result.status,'started');const output=await f.wait();assert.deepEqual(output.args,[f.file]);assert.equal(output.key,undefined);assert.equal(output.token,undefined);assert.equal(output.nodeOptions,undefined);assert.ok(!fs.existsSync(path.join(f.root,'no')));const again=await f.manager.open(f.request);assert.equal(again.replayed,false);assert.notEqual(again.status,'starting');await assert.rejects(f.manager.open({...f.request,path:'different.txt'}),/已绑定/)}finally{if(old===undefined)delete process.env.OPENAI_API_KEY;else process.env.OPENAI_API_KEY=old;f.cleanup()}
})
test('review/CAS validates executable identity and remote json_stdin carries explicit SSH context without local interpretation',async()=>{
 const f=fixture();try{
  const before=f.manager.configuration(),value={...before.preferences,handlers:[{...before.preferences.handlers[0],input:'json_stdin',supports_ssh:true}]};assert.throws(()=>f.manager.configure({preferences:value,revision:before.revision}),/核对/);f.manager.configure({preferences:value,revision:before.revision,reviewed:true});assert.throws(()=>f.manager.configure({preferences:value,revision:before.revision,reviewed:true}),/变化/)
  f.request.remote={profile_id:'ssh-profile',host_id:'remote-host',generation:'generation-1',revision:'revision-1'};Object.assign(f.target,f.request.remote);f.target.remote=true;f.target.path='/remote/project/a.ts';f.target.root='/remote/project';f.request.expected_root=f.target.root;f.target.host_config={host:'reviewed-host',user:'fixture',port:22};const result=await f.manager.open(f.request);assert.equal(result.status,'started');const data=JSON.parse((await f.wait()).input);assert.equal(data.remotePath,'/remote/project/a.ts');assert.deepEqual(data.location,{line:7,column:3});assert.deepEqual(data.hostConfig,{host:'reviewed-host',user:'fixture',port:22});assert.ok(!('identity_file' in data.hostConfig));assert.ok(!('token' in data.hostConfig))
 }finally{f.cleanup()}
})
test('scope changes, unreviewed executable changes and unsupported SSH never launch',async()=>{
 const f=fixture();try{f.target.project_id='other';await assert.rejects(f.manager.open(f.request),/不一致/);f.target.project_id='project';f.request.remote={profile_id:'ssh-profile',host_id:'remote-host',generation:'generation-1',revision:'revision-1'};Object.assign(f.target,f.request.remote);f.target.remote=true;await assert.rejects(f.manager.open(f.request),/未声明/);f.target.remote=false;delete f.request.remote;fs.appendFileSync(f.program,'// changed\n');await assert.rejects(f.manager.open(f.request),/程序已变化/);assert.ok(!fs.existsSync(f.out))}finally{f.cleanup()}
})
test('cold unknown and concurrent same-ID mismatch are never replayed; manual reconciliation remains explicit',async()=>{
 const f=fixture();try{
  const fingerprint=digest(JSON.stringify(f.request));f.options.save({...f.read(),receipts:[{id:f.request.operation_id,fingerprint,status:'starting'}]});let spawns=0;const cold=new ExternalEditors({...f.options,spawnProcess:()=>{spawns++;throw Error('must not launch')}});assert.equal((await cold.open(f.request)).status,'unknown');assert.equal(spawns,0);assert.throws(()=>cold.resolve({operation_id:f.request.operation_id}),/核对/);cold.resolve({operation_id:f.request.operation_id,reviewed:true});cold.clear({reviewed:true});assert.equal(cold.inspect(f.request.operation_id).status,'not_found')
  let release;const held=new ExternalEditors({...f.options,prepare:()=>new Promise(resolve=>release=resolve)}),request={...f.request,launch_epoch:held.configuration().launch_epoch,operation_id:'operation-held-001'};const first=held.open(request);await assert.rejects(held.open({...request,path:'other'}),/已绑定/);assert.equal(held.inspect('operation-held-001').status,'preparing');release({...f.target,project_id:'other'});await assert.rejects(first,/不一致/)
 }finally{f.cleanup()}
})
test('invalid handlers fail closed and a command replaced during target preparation is rejected',async()=>{
 const f=fixture();try{for(const value of [{...f.read().preferences,handlers:[{id:'fixture',label:'x',command:f.program,args:'shell'}]},{...f.read().preferences,handlers:[{id:'fixture',label:'x',command:f.program,supports_ssh:true,input:'path'}]},{...f.read().preferences,preferred:'missing'}])assert.throws(()=>preferences(value));const manager=new ExternalEditors({...f.options,prepare:async()=>{fs.appendFileSync(f.program,'// switched after review\n');return f.target}});await assert.rejects(manager.open(f.request),/准备期间变化/);assert.ok(!fs.existsSync(f.out))}finally{f.cleanup()}
})
test('per-project preference changes never accept a replaced executable or an unapproved per-open command',async()=>{
 const f=fixture();try{let config=f.manager.configuration();f.manager.prefer({project_id:'project',handler_id:'fixture',revision:config.revision});assert.equal(f.manager.configuration().preferences.projects.project,'fixture');await assert.rejects(f.manager.open({...f.request,command:'/bin/sh'}),/不受支持/);config=f.manager.configuration();fs.appendFileSync(f.program,'// replacement\n');assert.throws(()=>f.manager.prefer({project_id:'another',handler_id:'fixture',revision:config.revision}),/程序已变化/);assert.ok(!fs.existsSync(f.out))}finally{f.cleanup()}
})
test('clearing confirmed launch history rotates durable epoch and never relaunches an old request after restart',async()=>{
 const f=fixture(),children=[];try{
  const manager=new ExternalEditors({...f.options,spawnProcess:(...args)=>{const child=require('node:child_process').spawn(...args);children.push(child);return child}}),before=manager.configuration()
  assert.match(before.launch_epoch,/^[-a-f0-9]{36}$/);assert.equal(f.read().launch_epoch,before.launch_epoch)
  assert.equal((await manager.open(f.request)).status,'started');const exited=require('node:events').once(children[0],'exit');await f.wait();await exited
  const oldReceipt=await manager.open(f.request);assert.equal(oldReceipt.status,'launcher_exited');assert.equal(children.length,1)
  manager.clear({reviewed:true});const after=manager.configuration();assert.notEqual(after.launch_epoch,before.launch_epoch);assert.notEqual(after.revision,before.revision);assert.equal(manager.inspect(f.request.operation_id).status,'not_found')
  const cold=new ExternalEditors({...f.options,spawnProcess:(...args)=>{const child=require('node:child_process').spawn(...args);children.push(child);return child}});assert.equal(cold.configuration().launch_epoch,after.launch_epoch)
  await assert.rejects(cold.open(f.request),/代次已变化/);await assert.rejects(cold.open({...f.request,launch_epoch:undefined}),/代次已变化/);assert.equal(children.length,1)
  assert.equal((await cold.open({...f.request,operation_id:'operation-fresh-after-clear',launch_epoch:after.launch_epoch})).status,'started');await require('node:events').once(children[1],'exit');assert.equal(children.length,2)
 }finally{f.cleanup()}
})
test('history clear retains uncertain receipts and old epoch matching receipts never replay',async()=>{
 const f=fixture();try{
  const first={id:f.request.operation_id,fingerprint:digest(JSON.stringify(f.request)),status:'starting'},secondRequest={...f.request,operation_id:'operation-known-unknown'},second={id:secondRequest.operation_id,fingerprint:digest(JSON.stringify(secondRequest)),status:'unknown'}
  f.options.save({...f.read(),receipts:[first,second,{id:'operation-confirmed',status:'started'}]});let spawns=0;const manager=new ExternalEditors({...f.options,spawnProcess:()=>{spawns++;throw Error('must not launch')}})
  manager.clear({reviewed:true});assert.deepEqual(f.read().receipts,[first,second]);assert.equal((await manager.open(f.request)).status,'unknown');assert.equal((await manager.open(secondRequest)).status,'unknown');assert.equal(spawns,0)
 }finally{f.cleanup()}
})
test('clearing history during target preparation rejects the old active request without a launch',async()=>{
 const f=fixture();try{
  let release,spawns=0;const manager=new ExternalEditors({...f.options,prepare:()=>new Promise(resolve=>release=resolve),spawnProcess:()=>{spawns++;throw Error('must not launch')}}),first=manager.open(f.request),rejected=assert.rejects(first,/准备期间变化/)
  manager.clear({reviewed:true});const same=assert.rejects(manager.open(f.request),/准备期间变化/);release(f.target);await Promise.all([rejected,same]);assert.equal(spawns,0);assert.deepEqual(f.read().receipts,[]);await assert.rejects(manager.open(f.request),/代次已变化/)
 }finally{f.cleanup()}
})
test('same relative file cannot redirect to a different root or changed project grants',async()=>{
 const f=fixture();try{
  let spawns=0;const manager=new ExternalEditors({...f.options,spawnProcess:()=>{spawns++;throw Error('must not launch')}})
  for(const target of [{...f.target,root:path.dirname(f.root)},{...f.target,project_fingerprint:'b'.repeat(64)}]){f.options.prepare=async()=>target;manager.prepare=f.options.prepare;await assert.rejects(manager.open(f.request),/目录或授权已变化/)}
  manager.prepare=async()=>f.target;for(const field of ['expected_root','expected_project_fingerprint']){const request={...f.request};delete request[field];await assert.rejects(manager.open(request),/目录或授权已变化/)}
  assert.equal(spawns,0);assert.deepEqual(f.read().receipts,[])
 }finally{f.cleanup()}
})
