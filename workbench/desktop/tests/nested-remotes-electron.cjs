const {_electron:electron}=require('playwright'),assert=require('node:assert/strict'),fs=require('node:fs/promises'),os=require('node:os'),path=require('node:path'),http=require('node:http')
const A='aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',B='bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb',GEN='remote-session-'+'b'.repeat(32),TOKEN='synthetic-native-nested-token'
;(async()=>{
 const temp=await fs.mkdtemp(path.join(os.tmpdir(),'nexus-native-nested-')),root=path.join(temp,'workspace');await fs.mkdir(root);let disconnected=0,privateHits=0,app
 const peer=http.createServer(async(req,res)=>{
  assert.equal(req.headers['x-workbench-desktop-token'],TOKEN);assert.equal(req.headers.cookie,undefined)
  const json=value=>{res.setHeader('content-type','application/json');res.end(JSON.stringify(value))}
  if(req.url==='/api/host-identity')return json({host_id:A,protocol:1})
  assert.equal(req.headers['x-workbench-expected-host-id'],A)
  if(req.url==='/api/remote-hosts/relay-capabilities')return json({host_id:A,relay_protocol:1})
  if(req.url==='/api/remote-hosts')return json({revision:'native-fixture',profiles:[{id:'child',name:'Nested B',expected_host_id:B,connection:null}]})
  if(req.url==='/api/remote-hosts/child/connect')return json({profile_id:'child',host_id:B,generation:GEN,origin:'http://127.0.0.1:1',url:'http://127.0.0.1:1/?ticket=peer-only',lineage:[A,B]})
  if(req.url==='/api/remote-hosts/child/disconnect'){let body='';for await(const chunk of req)body+=chunk;assert.equal(JSON.parse(body).generation,GEN);disconnected++;return json({disconnected:'child'})}
  if(req.url==='/api/sensitive'){privateHits++;return json({private:true})}
  const prefix=`/api/remote-relay/child/${GEN}/${B}`
  if(req.url===prefix+'/'||req.url===prefix){res.setHeader('content-type','text/html');return res.end('<html><h1 id="leaf">Native nested B</h1></html>')}
  if(req.url==='/'){res.setHeader('content-type','text/html');return res.end('<html><h1 id="parent">Native A</h1><button id="open" onclick="fetch(\'/api/remote-hosts/child/connect\',{method:\'POST\',headers:{\'content-type\':\'application/json\'},body:JSON.stringify({revision:\'native-fixture\',reviewed:true})}).then(r=>r.json()).then(v=>window.open(v.url,\'_blank\'))">Open child</button></html>')}
  res.statusCode=404;res.end('fixture missing')
 });await new Promise(resolve=>peer.listen(0,'127.0.0.1',resolve))
 try{
  app=await electron.launch({args:[process.env.DESKTOP_APP_DIR||path.resolve(__dirname,'..'),'--user-data',path.join(temp,'profile'),'--data',path.join(temp,'data'),'--workspace',root],env:{...process.env,SHELL:'/bin/sh',WORKBENCH_BIN:process.env.WORKBENCH_BIN||path.resolve(__dirname,'../../../codex-rs/target/debug/codex-workbench')},timeout:30000})
  const page=await app.firstWindow();page.setDefaultTimeout(15000);await page.waitForURL('app://workbench/index.html');await page.getByLabel('描述你想完成的任务').waitFor()
  await app.evaluate(({dialog,shell})=>{globalThis.nestedProbe={dialogs:0,external:0};dialog.showMessageBox=async()=>{globalThis.nestedProbe.dialogs++;return {response:0}};shell.openExternal=async()=>{globalThis.nestedProbe.external++}})
  const value=await page.evaluate(async({url,A,TOKEN})=>{const api=async(path,body)=>{const r=await fetch('/api/remote-hosts'+path,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)}),v=await r.json();if(!r.ok)throw Error(v.detail);return v};const saved=await api('',{revision:null,profile:{name:'Native A',transport:'https',url,expected_host_id:A,token:TOKEN,ssh_host:'',ssh_user:''}});return api('/'+saved.profile.id+'/connect',{revision:saved.revision,reviewed:true})},{url:`http://127.0.0.1:${peer.address().port}`,A,TOKEN})
  const waitingA=app.waitForEvent('window');await page.evaluate(v=>window.workbenchDesktop.openRemoteWindow({...v,name:'Native A'}),value);const parent=await waitingA;await parent.locator('#parent').waitFor()
  const waitingB=app.waitForEvent('window');await parent.locator('#open').click();const leaf=await waitingB;await leaf.locator('#leaf').waitFor();assert.notEqual(new URL(parent.url()).origin,new URL(leaf.url()).origin)
  assert.deepEqual(await leaf.evaluate(()=>({node:typeof require,process:typeof process,bridge:typeof window.workbenchDesktop})),{node:'undefined',process:'undefined',bridge:'undefined'})
  await parent.evaluate(()=>window.open('http://127.0.0.1:9/','_blank'));for(let n=0;n<100;n++){if(await app.evaluate(()=>globalThis.nestedProbe.dialogs)>0)break;await new Promise(r=>setTimeout(r,20))}assert.equal(await app.evaluate(()=>globalThis.nestedProbe.external),0);assert.equal(app.windows().length,3)
  await page.evaluate(async v=>{const r=await fetch(`/api/remote-hosts/${v.profile_id}/disconnect`,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({generation:v.generation})});if(!r.ok)throw Error(await r.text())},value)
  assert.equal(disconnected,1);assert.equal(privateHits,0);assert.equal(await leaf.evaluate(()=>fetch('/api/tool').then(r=>r.ok).catch(()=>false)),false)
  console.log('PASS: real native parent/child windows, registry/ticket binding, isolated origins, no privileged remote preload, unregistered loopback denied, owned exact-generation cleanup')
 }finally{if(app){const child=app.process(),kill=setTimeout(()=>{if(child.exitCode===null)child.kill('SIGKILL')},8000);kill.unref();await app.close().catch(()=>{});clearTimeout(kill)}await new Promise(resolve=>peer.close(resolve));await fs.rm(temp,{recursive:true,force:true})}
})().catch(error=>{console.error(error);process.exitCode=1})
