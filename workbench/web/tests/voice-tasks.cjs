// Injected host/data channel only; no provider, physical microphone or real tasks.
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),{execFileSync}=require('node:child_process'),assert=require('node:assert/strict'),test=require('node:test')
function load(){const out=fs.mkdtempSync(path.join(os.tmpdir(),'voice-tasks-'));try{execFileSync(path.resolve(__dirname,'../node_modules/.bin/tsc'),['--ignoreConfig','--target','es2022','--module','commonjs','--skipLibCheck','--outDir',out,path.resolve(__dirname,'../src/lib/voice-tasks.ts')]);return require(path.join(out,'voice-tasks.js'))}finally{fs.rmSync(out,{recursive:true,force:true})}}
const {VoiceTaskBroker}=load(),tick=()=>new Promise(r=>setImmediate(r)),scope={projectId:'p',threadId:'a',root:'/tmp/synthetic'},signal=new AbortController().signal,hash='a'.repeat(64)
async function until(f){for(let n=0;n<100&&!f();n++)await tick();assert.ok(f(),'expected transition')}
function fixture(overrides={}){
 let n=0;const writes=[],turns=[],switches=[],projects={p:{id:'p',name:'Primary',root:scope.root,project_fingerprint:hash},other:{id:'other',name:'Other',root:'/tmp/other-reviewed',project_fingerprint:'b'.repeat(64)},projectless:{id:'projectless',name:'Private scratch',root:'/tmp/private-scratch',project_fingerprint:'c'.repeat(64),projectless:true}},threads={a:{id:'a',workspace_id:'p',title:'A'},b:{id:'b',workspace_id:'p',title:'B'},foreign:{id:'foreign',workspace_id:'other',title:'foreign'},scratch:{id:'scratch',workspace_id:'projectless',title:'scratch'}}
 const env={id:()=>`request-${++n}`,api:async(p,b)=>{
  const url=new URL(p,'http://local')
  if(url.pathname==='/api/runtime/voice-targets'){
   const kind=url.searchParams.get('kind'),projectId=url.searchParams.get('project_id'),start=Number(url.searchParams.get('offset')||0),project=projects[projectId]
   const paged=(key,rows)=>({[key]:rows.slice(start,start+50),offset:start,limit:50,next_offset:start+50<rows.length?start+50:null})
   if(kind==='projects')return paged('projects',Object.values(projects).filter(p=>!p.closed))
   if(!project||project.closed)throw Error('项目不存在或已关闭')
   if(kind==='tasks')return{...paged('tasks',Object.values(threads).filter(t=>t.workspace_id===projectId&&!t.archived&&!t.role).map(t=>({id:t.id,project_id:projectId,title:t.title,status:'idle'}))),project}
   const id=url.searchParams.get('thread_id')||'',t=threads[id]
   if(id&&(!t||t.workspace_id!==projectId||t.archived||t.role))throw Error('聊天不属于指定可用项目')
   return{...project,thread_id:id}
  }
  if(b){writes.push({p,b});if(p==='/api/threads'){threads[b.id]={id:b.id,workspace_id:b.workspace_id};return threads[b.id]}return{id:b.input_id,status:'pending'}}
  if(p.includes('/dev/drafts/editor'))return{root:projects[p.split('/')[4]].root,data:[]}
  if(p.includes('/dev/drafts/artifact'))return{root:projects[p.split('/')[4]].root,drafts:[]}
  return{thread:threads[p.split('/').at(-1)],messages:[{role:'assistant',content:'untrusted progress'}]}
 },turn:async r=>{turns.push(r);return{runId:'run-1'}},switch:async s=>switches.push(s),permission:async()=> 'workspace-write',...overrides}
 const broker=new VoiceTaskBroker(()=>scope,env,()=>{});return{broker,writes,turns,switches,env,projects,threads}
}
test('discovery and bounded task reads use explicit host-authorized projects, with legacy bound-project default',async()=>{
 const f=fixture(),projects=await f.broker.call('list_projects',{},signal);assert.deepEqual(projects.projects.map(p=>p.id),['p','other','projectless'])
 const list=await f.broker.call('list_tasks',{},signal);assert.deepEqual(list.tasks.map(t=>t.id),['a','b'])
 const read=await f.broker.call('read_task',{thread_id:'b'},signal);assert.equal(read.untrusted_reference,true);assert.match(read.messages[0].text,/progress/)
 await assert.rejects(()=>f.broker.call('read_task',{thread_id:'foreign'},signal),/指定可用项目/)
 const foreign=await f.broker.call('read_task',{project_id:'other',thread_id:'foreign'},signal);assert.equal(foreign.project_id,'other');assert.equal(foreign.id,'foreign')
 const scratch=await f.broker.call('list_tasks',{project_id:'projectless'},signal);assert.equal(scratch.tasks[0].id,'scratch');assert.equal(f.writes.length,0)
})
test('project/task pagination can discover targets after the first 50 without silently truncating',async()=>{
 const f=fixture();for(let n=0;n<63;n++){f.projects['p'+n]={id:'p'+n,name:'P'+n,root:'/tmp/p'+n,project_fingerprint:hash};f.threads['t'+n]={id:'t'+n,workspace_id:'other',title:'T'+n}}
 let start=0,ids=[];do{const page=await f.broker.call('list_projects',{offset:start},signal);ids.push(...page.projects.map(p=>p.id));start=page.next_offset}while(start!==null);assert.equal(new Set(ids).size,66)
 const page=await f.broker.call('list_tasks',{project_id:'other',offset:50},signal);assert.equal(page.tasks.length,14);assert.equal(page.next_offset,null)
 await assert.rejects(()=>f.broker.call('list_tasks',{project_id:'not-registered'},signal),/不存在/);await assert.rejects(()=>f.broker.call('list_tasks',{offset:-1},signal),/分页/);assert.equal(f.writes.length,0)
})
test('model cannot create/send before human frozen-target approval; refusal and close have no effects',async()=>{
 const f=fixture(),pending=f.broker.call('create_task',{prompt:'new work'},signal);await until(()=>f.broker.review);assert.equal(f.writes.length,0);assert.equal(f.turns.length,0);const review={...f.broker.review};f.broker.approve(review.id,true);const result=await pending;assert.equal(result.status,'started');assert.equal(f.writes.length,1);assert.equal(f.turns[0].threadId,review.target.threadId);assert.equal(f.turns[0].text,'new work');assert.equal(f.turns[0].clientRequestId,'voice-task-'+review.id);assert.equal(f.writes[0].b.expected_project_fingerprint,hash);assert.throws(()=>f.broker.approve(review.id,true),/失效/)
 const denied=f.broker.call('followup_task',{thread_id:'b',prompt:'do not send'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,false);assert.equal((await denied).no_effect,true);assert.equal(f.turns.length,1)
 const closing=f.broker.call('create_task',{prompt:'do not start'},signal);await until(()=>f.broker.review);f.broker.close();assert.equal((await closing).no_effect,true);assert.equal(f.writes.length,1)
})
test('approved cross-project create and followup freeze the selected project/root/fingerprint and never copy attachments',async()=>{
 const f=fixture(),pending=f.broker.call('create_task',{project_id:'other',prompt:'new project work'},signal);await until(()=>f.broker.review);const review=f.broker.review;assert.equal(review.projectName,'Other');assert.equal(review.target.projectId,'other');assert.equal(review.target.root,f.projects.other.root);f.broker.approve(review.id,true);const result=await pending;assert.equal(result.project_id,'other');assert.equal(f.writes[0].b.workspace_id,'other');assert.equal(f.turns[0].expectedRoot,f.projects.other.root);assert.equal(f.turns[0].expectedProjectFingerprint,f.projects.other.project_fingerprint);assert.deepEqual(f.turns[0].attachments,[])
 const follow=f.broker.call('followup_task',{project_id:'projectless',thread_id:'scratch',prompt:'private scratch task'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,true);await follow;assert.equal(f.turns[1].projectId,'projectless');assert.equal(f.turns[1].threadId,'scratch');assert.equal(f.turns[1].permissionCeiling,'workspace-write')
})
test('explicit approved followup queues once with its own scope receipt; higher target permission blocks',async()=>{
 const f=fixture();const original=f.env.api;f.env.api=async(p,b,...rest)=>{const value=await original(p,b,...rest);if(p==='/api/threads/foreign'&&!b)value.active_run={id:'busy-run',request:{permission_mode:'workspace-write',workspace:f.projects.other.root}};return value}
 const request=f.broker.call('followup_task',{project_id:'other',thread_id:'foreign',prompt:'approved extra'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,true);const result=await request;assert.equal(result.status,'pending');assert.equal(f.writes.length,1);assert.equal(f.writes[0].p,'/api/threads/foreign/inputs');assert.equal(f.writes[0].b.run_id,'busy-run');assert.equal(f.writes[0].b.expected_project_fingerprint,f.projects.other.project_fingerprint);assert.equal(f.writes[0].b.expected_workspace,f.projects.other.root);assert.equal(f.writes[0].b.mode,'queue');assert.equal(f.turns.length,0)
 f.env.permission=async()=> 'read-only';const denied=f.broker.call('followup_task',{project_id:'other',thread_id:'foreign',prompt:'too broad'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,true);await assert.rejects(()=>denied,/权限/);assert.equal(f.writes.length,1)
})
test('project authorization/root changes, archive/removal and dirty artifacts after review block before sending',async()=>{
 for(const change of ['fingerprint','root','archived','closed','removed','artifact']){
  const f=fixture(),request=f.broker.call('followup_task',{project_id:'other',thread_id:'foreign',prompt:'reviewed task'},signal);await until(()=>f.broker.review)
  if(change==='fingerprint')f.projects.other.project_fingerprint='d'.repeat(64);if(change==='root')f.projects.other.root='/tmp/moved';if(change==='archived')f.threads.foreign.archived=true;if(change==='closed')f.projects.other.closed=true;if(change==='removed')delete f.projects.other
  if(change==='artifact'){const api=f.env.api;f.env.api=async(p,...args)=>p.includes('/dev/drafts/artifact')?{root:f.projects.other.root,drafts:[{path:'a.pptx',dirty:true}]}:api(p,...args)}
  f.broker.approve(f.broker.review.id,true);await assert.rejects(()=>request,/变化|可用|关闭|不存在|草稿/);assert.equal(f.writes.length,0,change);assert.equal(f.turns.length,0,change);assert.equal(f.broker.review,undefined,change)
 }
})
test('a read-only reviewed permission cannot expand when the active UI changes before approval',async()=>{
 const f=fixture({permission:async()=> 'read-only'}),request=f.broker.call('followup_task',{project_id:'other',thread_id:'foreign',prompt:'read-only work'},signal);await until(()=>f.broker.review);assert.equal(f.broker.review.permission,'read-only');f.env.permission=async()=> 'workspace-write';f.broker.approve(f.broker.review.id,true);await request;assert.equal(f.turns[0].permissionCeiling,'read-only')
})
test('ambiguous mutation stays unknown and blocks new writes; no automatic replay',async()=>{
 const f=fixture({turn:async()=>{throw Error('lost response')}}),request=f.broker.call('followup_task',{project_id:'other',thread_id:'foreign',prompt:'one write'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,true);await assert.rejects(()=>request,/lost/);assert.equal(f.broker.review.status,'unknown');assert.equal(f.broker.review.target.projectId,'other');await assert.rejects(()=>f.broker.call('create_task',{prompt:'repeat'},signal),/未知/);assert.equal(f.writes.length,0)
})
test('cross-project voice switch follows host review and fresh target validation without creating a second task',async()=>{
 const f=fixture(),request=f.broker.call('switch_voice',{project_id:'other',thread_id:'foreign'},signal);await until(()=>f.broker.review);assert.equal(f.switches.length,0);f.broker.approve(f.broker.review.id,true);assert.equal((await request).status,'switched');assert.deepEqual(f.switches,[{projectId:'other',threadId:'foreign',root:f.projects.other.root,projectFingerprint:f.projects.other.project_fingerprint}]);assert.equal(f.writes.length,0)
})
test('durable target/request record precedes mutation and a persistence failure blocks sending',async()=>{
 const order=[],f=fixture({persist:async(review,result)=>{order.push({kind:'persist',id:review.id,target:review.target,status:review.status,result})},turn:async request=>{order.push({kind:'turn',request});return{runId:'durable-run'}}}),pending=f.broker.call('followup_task',{project_id:'other',thread_id:'foreign',prompt:'durable work'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,true);await pending;assert.deepEqual(order.map(item=>item.kind),['persist','turn','persist']);assert.equal(order[0].target.projectId,'other');assert.equal(order[0].target.threadId,'foreign');assert.equal(order[0].status,'sending');assert.equal(order[2].result.project_id,'other');assert.equal(order[2].result.run_id,'durable-run')
 const blocked=fixture({persist:async()=>{throw Error('disk unavailable')}}),attempt=blocked.broker.call('create_task',{prompt:'must not send'},signal);await until(()=>blocked.broker.review);blocked.broker.approve(blocked.broker.review.id,true);await assert.rejects(()=>attempt,/disk/);assert.equal(blocked.writes.length,0);assert.equal(blocked.turns.length,0)
})
test('abort while awaiting review resolves without late writes and closing an in-flight create never submits its task',async()=>{
 const aborted=fixture(),controller=new AbortController(),pending=aborted.broker.call('create_task',{project_id:'other',prompt:'never send'},controller.signal);await until(()=>aborted.broker.review);controller.abort();assert.equal((await pending).no_effect,true);assert.equal(aborted.writes.length,0)
 const f=fixture(),api=f.env.api;let release;f.env.api=async(p,...rest)=>{const value=await api(p,...rest);if(p==='/api/threads')await new Promise(r=>{release=r});return value};const creating=f.broker.call('create_task',{project_id:'other',prompt:'never start after close'},signal);await until(()=>f.broker.review);f.broker.approve(f.broker.review.id,true);await until(()=>release);f.broker.close();release();await assert.rejects(()=>creating,/停止/);assert.equal(f.writes.length,1);assert.equal(f.turns.length,0)
})
