const {test}=require('node:test')
const assert=require('node:assert/strict')
const fs=require('node:fs/promises')
const os=require('node:os')
const path=require('node:path')
const {parseArgs,externalUrl,trustedPage,saveSettings,readSettings}=require('../src/config.cjs')
const {createProtocol}=require('../src/protocol.cjs')
const {MANIFEST,sourceIdentity,referenceIdentity,createBuildManifest,readBuildIdentity,readBuildIdentityAsync}=require('../src/build-identity.cjs')
const {execFileSync}=require('node:child_process')
const {writeBuildReceipt,verifyBuildReceipt}=require('../src/build-receipt.cjs')
const {BackendHost,backendEnvironment,backendEnvironmentAsync,isMacProtectedPath,parseBootStageLine}=require('../src/backend.cjs')
const {pickDirectory}=require('../src/data-access.cjs')

test('data recovery selects only the configured existing directory and never changes bindings',async()=>{
 const temp=await fs.mkdtemp(path.join(os.tmpdir(),'nexus-data-picker-')),data=path.join(temp,'data'),other=path.join(temp,'other')
 await fs.mkdir(data);await fs.mkdir(other);await fs.writeFile(path.join(data,'keep'),'preserved')
 let options,calls=0;const owner={},dialog={showOpenDialog:async(window,value)=>{assert.equal(window,owner);options=value;calls++;return{canceled:false,filePaths:[data]}}}
 try{
  assert.equal(await pickDirectory(dialog,owner,data,'data'),data)
  assert.equal(options.defaultPath,data);assert.deepEqual(options.properties,['openDirectory'])
  assert.equal(await fs.readFile(path.join(data,'keep'),'utf8'),'preserved')
  const prior=calls;await assert.rejects(pickDirectory(dialog,owner,data,'outside'),/用途无效/);assert.equal(calls,prior)
  dialog.showOpenDialog=async()=>({canceled:true,filePaths:[]});assert.equal(await pickDirectory(dialog,owner,data,'data'),null)
  dialog.showOpenDialog=async()=>({canceled:false,filePaths:[other]});await assert.rejects(pickDirectory(dialog,owner,data,'data'),/请选择原数据目录/)
  await fs.symlink(data,path.join(temp,'alias'));dialog.showOpenDialog=async()=>({canceled:false,filePaths:[path.join(temp,'alias')]});assert.equal(await pickDirectory(dialog,owner,data,'data'),path.join(temp,'alias'))
 }finally{await fs.rm(temp,{recursive:true,force:true})}
})

test('desktop SSH uses the local agent socket without forwarding unrelated credentials',()=>{
 const env=backendEnvironment({HOME:'/fixture/home',PATH:'/fixture/bin',SSH_AUTH_SOCK:'/fixture/agent.sock',GH_TOKEN:'not-forwarded',OPENAI_API_KEY:'not-forwarded',WORKBENCH_DESKTOP_TOKEN:'untrusted',WORKBENCH_JS_HOST:'/fixture/pinned-native-host',WORKBENCH_JS_HOST_SHA256:'a'.repeat(64)}, {browser:'/fixture/browser.js',node:'/fixture/electron'},'owned-token')
 assert.equal(env.SSH_AUTH_SOCK,'/fixture/agent.sock');assert.equal(env.WORKBENCH_DESKTOP_TOKEN,'owned-token');assert.equal(env.GH_TOKEN,undefined);assert.equal(env.OPENAI_API_KEY,undefined);assert.equal(env.WORKBENCH_JS_HOST,'/fixture/pinned-native-host');assert.equal(env.WORKBENCH_JS_HOST_SHA256,'a'.repeat(64))
})

test('Node worker selection is the owned desktop executable, never renderer or model configuration',()=>{
 const env=backendEnvironment({WORKBENCH_NODE_REPL_NODE:'/untrusted/from-ambient',WORKBENCH_NODE_REPL_NODE_SHA256:'0'.repeat(64),OPENAI_API_KEY:'not-forwarded'}, {browser:'/fixture/browser',node:process.execPath},'private-token')
 const actual=require('node:fs').realpathSync(process.execPath)
 assert.equal(env.WORKBENCH_NODE_REPL_NODE,actual);assert.equal(env.WORKBENCH_NODE_REPL_NODE_SHA256,require('../src/build-identity.cjs').hashFile(actual));assert.equal(env.OPENAI_API_KEY,undefined)
})

test('packaging rejects stale source and changed build outputs before sealing a bundle',async()=>{
 const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-build-receipt-'))
 const git=args=>execFileSync('git',args,{cwd:temp,stdio:'pipe'})
 const put=async(file,text)=>{await fs.mkdir(path.dirname(path.join(temp,file)),{recursive:true});await fs.writeFile(path.join(temp,file),text)}
 try{
  git(['init']);git(['config','user.name','Fixture']);git(['config','user.email','fixture@example.invalid'])
  await put('workbench/web/src/main.ts','original');git(['add','.']);git(['commit','-m','fixture'])
  for(const file of ['workbench/web/dist/index.html','workbench/browser/dist/server.js','workbench/bin/debug/codex-workbench'])await put(file,file)
  await put('codex-rs/workbench/src/node_repl_worker.cjs','trusted bootstrap');
  const binary=path.join(temp,'workbench/bin/debug/codex-workbench'),before=sourceIdentity(temp)
  const nodeDigest=require('../src/build-identity.cjs').hashFile(path.join(temp,'codex-rs/workbench/src/node_repl_worker.cjs'));assert.throws(()=>writeBuildReceipt(temp,binary,'debug',before,{js_runtime:true,bundled_js_host:false,node_repl:true,node_repl_worker_sha256:'0'.repeat(64)}));
  writeBuildReceipt(temp,binary,'debug',before,{js_runtime:true,bundled_js_host:false,node_repl:true,node_repl_worker_sha256:nodeDigest});assert.equal(verifyBuildReceipt(temp,binary,'debug').source.sha256,before.sha256)
  assert.throws(()=>writeBuildReceipt(temp,binary,'debug',before,{js_runtime:true,bundled_js_host:true}));
  await put('workbench/bin/debug/codex-workbench-js-host','selfbuilt fixture');assert.throws(()=>writeBuildReceipt(temp,binary,'debug',before,{js_runtime:true,bundled_js_host:false}));await fs.rm(path.join(temp,'workbench/bin/debug/codex-workbench-js-host'));
  await fs.appendFile(binary,'changed');assert.throws(()=>verifyBuildReceipt(temp,binary,'debug'));await put('workbench/bin/debug/codex-workbench','workbench/bin/debug/codex-workbench')
  await put('workbench/web/dist/extra.js','new output');assert.throws(()=>verifyBuildReceipt(temp,binary,'debug'));await fs.rm(path.join(temp,'workbench/web/dist/extra.js'))
  await put('workbench/web/src/main.ts','new source');assert.throws(()=>verifyBuildReceipt(temp,binary,'debug'));assert.throws(()=>writeBuildReceipt(temp,binary,'debug',before))
 }finally{await fs.rm(temp,{recursive:true,force:true})}
})

test('desktop arguments, URL/IPC scope and persistent binding',async()=>{
  assert.throws(()=>parseArgs(['--data']))
  assert.throws(()=>parseArgs(['--eval','do something']))
  assert.equal(parseArgs(['--data','/tmp/data']).data,'/tmp/data')
  for(const url of ['file:///etc/passwd','javascript:alert(1)','https://user:password@example.com/','codex://anything'])assert.equal(externalUrl(url),undefined)
  assert.equal(externalUrl('https://example.com/'),'https://example.com/')
  assert.equal(trustedPage('app://workbench/index.html'),true)
  for(const slug of ['general-settings','personalization'])assert.equal(trustedPage('app://workbench/settings/'+slug),true)
  for(const slug of ['unknown','general-settings/extra','../api/health'])assert.equal(trustedPage('app://workbench/settings/'+slug),false)
  assert.equal(trustedPage('app://workbench/api/health'),false)
  assert.equal(trustedPage('https://workbench/index.html'),false)
  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-desktop-settings-'))
  try {const file=path.join(temp,'desktop.json');saveSettings(file,{data:'/tmp/data',bounds:{width:1440,height:1000}});assert.equal(readSettings(file).data,'/tmp/data');if(process.platform!=='win32')assert.equal((await fs.stat(file)).mode&0o777,0o600)}finally{await fs.rm(temp,{recursive:true,force:true})}
})
test('stable app protocol bounds files, isolates origins and streams the API',async()=>{
  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-desktop-protocol-'))
  const web=path.join(temp,'web');await fs.mkdir(web)
  await fs.writeFile(path.join(web,'index.html'),'<html>workbench</html>')
  await fs.writeFile(path.join(temp,'secret.txt'),'not public')
  await fs.symlink(path.join(temp,'secret.txt'),path.join(web,'escape.txt'))
  let received
  const handler=createProtocol({web,assets:web,getBackend:()=>({fetch:async(endpoint,options)=>{
    received={endpoint,options}
    return new Response(new ReadableStream({start(controller){controller.enqueue(new TextEncoder().encode('first\n'));controller.enqueue(new TextEncoder().encode('second\n'));controller.close()}}),{headers:{'content-type':'application/x-ndjson'}})
  }})})
  const request=(url,origin,init={})=>Object.assign(new Request(url,init),{initiatorOrigin:origin})
  try {
    const page=await handler(request('app://workbench/index.html',undefined))
    assert.match(await page.text(),/workbench/);assert.match(page.headers.get('content-security-policy'),/script-src 'self'/)
    for(const slug of ['general-settings','personalization']){const route=await handler(request('app://workbench/settings/'+slug,undefined));assert.equal(route.status,200);assert.equal(await route.text(),'<html>workbench</html>')}
    assert.equal((await handler(request('app://workbench/settings/unknown',undefined))).status,404)
    await fs.writeFile(path.join(web,'mcp-app-proxy.html'),'<html>trusted proxy</html>')
    const proxy=await handler(request('app://workbench/mcp-app-proxy.html','app://workbench'))
    assert.match(proxy.headers.get('content-security-policy'),/frame-src blob:/);assert.match(proxy.headers.get('content-security-policy'),/connect-src 'none'/)
    assert.match(page.headers.get('content-security-policy'),/frame-src 'self'/)
    assert.match(page.headers.get('content-security-policy'),/frame-src 'self' http:\/\/127\.0\.0\.1:\*/)
    assert.match(page.headers.get('content-security-policy'),/connect-src 'self';/)
    assert.match(page.headers.get('content-security-policy'),/worker-src 'self'/)
    await fs.writeFile(path.join(web,'pdf.worker.mjs'),'export const worker=true')
    assert.match((await handler(request('app://workbench/pdf.worker.mjs',undefined))).headers.get('content-type'),/javascript/)
    await fs.mkdir(path.join(web,'assets'));await fs.writeFile(path.join(web,'assets/pdf.worker.min-fixture.mjs'),'export const worker=true')
    assert.match((await handler(request('app://workbench/assets/pdf.worker.min-fixture.mjs',undefined))).headers.get('content-security-policy'),/'wasm-unsafe-eval'/)
    assert.doesNotMatch(page.headers.get('content-security-policy'),/'wasm-unsafe-eval'|'unsafe-eval'/)
    assert.equal((await handler(request('app://workbench/escape.txt',undefined))).status,403)
    assert.equal((await handler(request('app://workbench/api/health','https://foreign.example'))).status,403)
    assert.equal((await handler(request('app://workbench/api/health',undefined))).status,403)
    const streamed=await handler(request('app://workbench/api/runs/stream','app://workbench',{method:'POST',headers:{'content-type':'application/json','authorization':'untrusted','x-workbench-desktop-token':'untrusted'},body:'{"prompt":"fixture"}'}))
    assert.equal(await streamed.text(),'first\nsecond\n')
    assert.equal(received.endpoint,'/api/runs/stream')
    assert.equal(received.options.headers.get('authorization'),null)
    assert.equal(received.options.headers.get('x-workbench-desktop-token'),null)
    assert.equal(streamed.headers.get('cache-control'),'no-store')
  }finally{await fs.rm(temp,{recursive:true,force:true})}
})
test('packaged build identity detects changed, missing and extra bundled bytes',async()=>{
  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-desktop-build-'))
  const runtime=path.join(temp,'workbench'),appAsar=path.join(temp,'app.asar')
  const helper='computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use'
  try {
    for(const file of ['web/index.html','web/assets/main.js','codex-workbench','codex-workbench-js-host','browser/dist/server.js','browser/package-lock.json','runtime.json',helper]){await fs.mkdir(path.dirname(path.join(runtime,file)),{recursive:true});await fs.writeFile(path.join(runtime,file),file)}
    await fs.writeFile(appAsar,'desktop source archive')
    const manifest=createBuildManifest({runtime,appAsar,source:{revision:'fixture',dirty:true,sha256:'fixture',fileCount:1},version:'0.1.0',profile:'debug'})
    const manifestFile=path.join(runtime,MANIFEST)
    await fs.writeFile(manifestFile,JSON.stringify(manifest))
    assert.equal(readBuildIdentity(runtime,appAsar,true).verification,'verified')
    assert.equal(manifest.artifacts.web.fileCount,2)
    assert.deepEqual(manifest.artifacts.web.files.map(file=>file.path),['assets/main.js','index.html'])
    const jsHost=path.join(runtime,'codex-workbench-js-host');await fs.rm(jsHost)
    assert.equal(readBuildIdentity(runtime,appAsar,true).verification,'mismatch')
    await fs.writeFile(jsHost,'codex-workbench-js-host')
    await fs.mkdir(path.join(runtime,'browser/node_modules/dependency'),{recursive:true});await fs.writeFile(path.join(runtime,'browser/node_modules/dependency/index.js'),'changed dependency')
    assert.equal(readBuildIdentity(runtime,appAsar,true).verification,'mismatch');assert.match(readBuildIdentity(runtime,appAsar,true).reason,/runtime/)
    await fs.rm(path.join(runtime,'browser/node_modules'),{recursive:true})
    for(const [file,reason] of [['web/index.html','webIndexSha256'],['web/assets/main.js','web'],['codex-workbench','kernelSha256'],['browser/dist/server.js','browser'],['browser/package-lock.json','browserLockSha256'],['runtime.json','runtimeConfigSha256'],[helper,'helperSha256']]) {
      const target=path.join(runtime,file),original=await fs.readFile(target)
      await fs.appendFile(target,'changed')
      assert.equal(readBuildIdentity(runtime,appAsar,true).verification,'mismatch')
      assert.match(readBuildIdentity(runtime,appAsar,true).reason,new RegExp(reason))
      await fs.writeFile(target,original)
    }
    await fs.writeFile(path.join(runtime,'web/assets/stale.js'),'extra stale bundle')
    assert.equal(readBuildIdentity(runtime,appAsar,true).verification,'mismatch')
    await fs.rm(path.join(runtime,'web/assets/stale.js'))
    await fs.appendFile(appAsar,'old desktop')
    assert.equal(readBuildIdentity(runtime,appAsar,true).reason,'desktopAsarSha256')
    await fs.writeFile(appAsar,'desktop source archive')
    await fs.rm(path.join(runtime,'codex-workbench'))
    assert.equal(readBuildIdentity(runtime,appAsar,true).verification,'unavailable')
    await fs.writeFile(manifestFile,JSON.stringify({...manifest,version:'different'}))
    assert.equal(readBuildIdentity(runtime,appAsar,true).reason,'manifest')
    assert.deepEqual(readBuildIdentity(runtime,appAsar,false),{verification:'development'})
  }finally{await fs.rm(temp,{recursive:true,force:true})}
})
test('source identity captures dirty/untracked product inputs without runtime data',async()=>{
  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-desktop-source-'))
  const git=args=>execFileSync('git',args,{cwd:temp,stdio:'pipe'})
  const put=async(file,value)=>{await fs.mkdir(path.dirname(path.join(temp,file)),{recursive:true});await fs.writeFile(path.join(temp,file),value)}
  try {
    git(['init']);git(['config','user.name','Fixture']);git(['config','user.email','fixture@example.invalid'])
    await put('workbench/web/src/main.ts','original');git(['add','.']);git(['commit','-m','fixture'])
    const clean=sourceIdentity(temp);assert.equal(clean.dirty,false)
    await put('workbench/web/src/main.ts','changed')
    const changed=sourceIdentity(temp);assert.equal(changed.dirty,true);assert.notEqual(changed.sha256,clean.sha256)
    await put('workbench/web/src/new.ts','untracked')
    const added=sourceIdentity(temp);assert.notEqual(added.sha256,changed.sha256);assert.equal(added.fileCount,2)
    await put('workbench/data/private.json','private runtime data')
    await put('workbench/analysis/reference.json','evidence')
    await put('workbench/web/.env','private setting')
    await put('workbench/web/src/.env.local','private source-adjacent setting')
    assert.deepEqual(sourceIdentity(temp),added)
    await put('workbench/licenses/engine-MIT.txt','redistributed native license')
    const licensed=sourceIdentity(temp);assert.equal(licensed.fileCount,3);assert.notEqual(licensed.sha256,added.sha256)
    await put('workbench/licenses/engine-MIT.txt','changed notice');assert.notEqual(sourceIdentity(temp).sha256,licensed.sha256)
    await fs.rm(path.join(temp,'workbench/web/src/main.ts'))
    assert.notEqual(sourceIdentity(temp).sha256,added.sha256)
    const reference=path.join(temp,'reference.json')
    await fs.writeFile(reference,JSON.stringify({version:'26.1007.71326',build:'20398',asarSha256:'a'.repeat(64),nativeHelperSha256:'b'.repeat(64),source:'/private/local/reference'}))
    assert.equal(referenceIdentity(reference).source,undefined)
    assert.equal(referenceIdentity(reference).nativeHelperSha256,'b'.repeat(64))
    await fs.writeFile(reference,JSON.stringify({version:'bad',asarSha256:'invalid'}))
    assert.throws(()=>referenceIdentity(reference),/Invalid reference/)
  }finally{await fs.rm(temp,{recursive:true,force:true})}
})
test('async build identity matches sync verification without blocking',async()=>{
  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-desktop-async-build-'))
  const runtime=path.join(temp,'workbench'),appAsar=path.join(temp,'app.asar')
  const helper='computer-use/NEXUS Computer Use.app/Contents/MacOS/nexus-computer-use'
  try {
    for(const file of ['web/index.html','web/assets/main.js','codex-workbench','browser/dist/server.js','browser/package-lock.json','runtime.json',helper]){await fs.mkdir(path.dirname(path.join(runtime,file)),{recursive:true});await fs.writeFile(path.join(runtime,file),file)}
    await fs.writeFile(appAsar,'desktop source archive')
    const manifest=createBuildManifest({runtime,appAsar,source:{revision:'fixture',dirty:false,sha256:'fixture',fileCount:1},version:'0.6.16',profile:'release'})
    await fs.writeFile(path.join(runtime,MANIFEST),JSON.stringify(manifest))
    const syncRes=readBuildIdentity(runtime,appAsar,true)
    const asyncRes=await readBuildIdentityAsync(runtime,appAsar,true)
    assert.deepEqual(asyncRes,syncRes)
    assert.equal(asyncRes.verification,'verified')
    await fs.appendFile(path.join(runtime,'codex-workbench'),'tampered')
    const mismatch=await readBuildIdentityAsync(runtime,appAsar,true)
    assert.equal(mismatch.verification,'mismatch')
    assert.match(mismatch.reason,/kernelSha256/)
    assert.deepEqual(await readBuildIdentityAsync(runtime,appAsar,false),{verification:'development'})
  }finally{await fs.rm(temp,{recursive:true,force:true})}
})
test('backend startup detects macOS protected paths, parses boot stages and extends timeout during TCC wait',async()=>{
  assert.equal(isMacProtectedPath('/Users/alice/Documents/NEXUS','/Users/alice','darwin'),true)
  assert.equal(isMacProtectedPath('/Users/alice/Desktop/proj','/Users/alice','darwin'),true)
  assert.equal(isMacProtectedPath('/Users/alice/Downloads/work','/Users/alice','darwin'),true)
  assert.equal(isMacProtectedPath('/Users/alice/Library/Application Support/NEXUS','/Users/alice','darwin'),false)
  assert.equal(isMacProtectedPath('/Users/alice/Documents/NEXUS','/Users/alice','linux'),false)
  assert.deepEqual(parseBootStageLine('WORKBENCH_BOOT_STAGE={"stage":"lock","elapsed_ms":12}'),{stage:'lock',elapsed_ms:12})
  assert.equal(parseBootStageLine('ordinary stderr output'),null)

  const envAsync=await backendEnvironmentAsync({},{browser:'/fixture/browser',node:process.execPath},'private-token')
  const envSync=backendEnvironment({},{browser:'/fixture/browser',node:process.execPath},'private-token')
  assert.equal(envAsync.WORKBENCH_NODE_REPL_NODE,envSync.WORKBENCH_NODE_REPL_NODE)
  assert.equal(envAsync.WORKBENCH_NODE_REPL_NODE_SHA256,envSync.WORKBENCH_NODE_REPL_NODE_SHA256)

  const temp=await fs.mkdtemp(path.join(os.tmpdir(),'workbench-desktop-tcc-'))
  const docs=path.join(temp,'Documents','NEXUS')
  const web=path.join(temp,'web'),browser=path.join(temp,'browser.js'),fakeBin=path.join(temp,'fake-backend.cjs')
  await fs.mkdir(docs,{recursive:true});await fs.mkdir(web,{recursive:true})
  await fs.writeFile(path.join(web,'index.html'),'<html></html>');await fs.writeFile(browser,'// fixture')
  await fs.writeFile(fakeBin,`#!${process.execPath}\nconst http=require('node:http');\nif(process.argv.includes('--build-info')){process.exit(99)}\nprocess.stderr.write('WORKBENCH_BOOT_STAGE={"stage":"lock","elapsed_ms":5}\\n');\nsetTimeout(()=>{\n  process.stderr.write('WORKBENCH_BOOT_STAGE={"stage":"sqlite","elapsed_ms":350}\\n');\n  const srv=http.createServer((req,res)=>{res.setHeader('content-type','application/json');res.end(JSON.stringify({status:'ok',kernel:{app_server:true}}))});\n  srv.listen(0,'127.0.0.1',()=>{console.log('Codex 工作台：http://127.0.0.1:'+srv.address().port)});\n  process.stdin.resume();process.stdin.on('end',()=>{srv.close(()=>process.exit(0))});\n},350);\n`,{mode:0o755})
  const host=new BackendHost({
    binary:fakeBin,web,browser,data:docs,workspace:docs,node:process.execPath,
    verifiedBuild:{app_server:true,desktop_host:true},
    home:temp,platform:'darwin',startupTimeoutMs:200,tccNoticeMs:60,tccTimeoutMs:2500,
  })
  const notices=[],stages=[]
  host.on('tcc-wait',msg=>notices.push(msg))
  host.on('stage',s=>stages.push(s.stage))
  try {
    const health=await host.start()
    assert.equal(health.kernel.app_server,true)
    assert.equal(notices.length,1)
    assert.match(notices[0],/macOS/)
    assert.deepEqual(stages,['lock','sqlite'])
    assert.equal(host.bootTimings.stages.lock,5)
    assert.equal(host.bootTimings.stages.sqlite,350)
  }finally{await host.stop();await fs.rm(temp,{recursive:true,force:true})}
})
