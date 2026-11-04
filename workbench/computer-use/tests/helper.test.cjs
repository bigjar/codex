const {test}=require('node:test')
const assert=require('node:assert/strict')
const {spawn,spawnSync}=require('node:child_process')
const path=require('node:path')
const {createInterface}=require('node:readline')
const binary=process.env.WORKBENCH_COMPUTER_HELPER || path.resolve(__dirname,'../bin/nexus-computer-use')

test('delayed snapshot context, geometry and key checks do not post events',()=>{
  const result=spawnSync(binary,['--self-test'],{encoding:'utf8',timeout:10000})
  assert.equal(result.status,0,result.stderr)
  assert.match(result.stdout,/self-test passed/)
})

test('JSON-lines reads are serialized and EOF exits without prompting or input',async()=>{
  const child=spawn(binary,[],{stdio:['pipe','pipe','pipe']})
  const output=[],errors=[]
  let stderr=''
  child.stderr.on('data',chunk=>stderr+=chunk)
  const lines=createInterface({input:child.stdout})
  lines.on('line',line=>{try{output.push(JSON.parse(line))}catch(error){errors.push(error)}})
  const exited=new Promise((resolve,reject)=>{child.once('error',reject);child.once('close',code=>resolve(code))})
  // No focus, permission request, snapshot or event-posting action is exercised on user windows.
  const requests=[
    {action:'status'},
    {action:'apps'},
    {action:'click',app_id:'com.nexus.invalid.test',window_id:1,revision:'forged',x:0,y:0},
    {action:'key',app_id:'com.nexus.invalid.test',window_id:1,revision:'forged',key:'Cmd+Q'},
    {action:'unsupported'},
    {action:'status',script:'not allowed'},
    ['invalid'],
    {action:'request_permissions',automatic:'invalid'},
    {action:'status'},
  ]
  child.stdin.end(requests.map(value=>JSON.stringify(value)).join('\n')+'\n')
  const timer=setTimeout(()=>child.kill('SIGKILL'),10000)
  try{assert.equal(await exited,0,stderr)}finally{clearTimeout(timer)}
  assert.deepEqual(errors,[])
  assert.equal(output.length,requests.length)
  assert.equal(output[0].ok,true)
  assert.equal(output[0].result.platform,'macos')
  assert.equal(typeof output[0].result.accessibility,'boolean')
  assert.equal(typeof output[0].result.screen_capture,'boolean')
  assert.equal(output[1].ok,true)
  assert.ok(Array.isArray(output[1].result.apps))
  assert.ok(output[1].result.apps.every(app=>typeof app.app_id==='string'))
  for(const item of output.slice(2,8)){
    assert.equal(item.ok,false)
    assert.equal(item.uncertain,false)
  }
  assert.match(output[2].error,/latest snapshot revision/)
  assert.match(output[4].error,/Unsupported action/)
  assert.match(output[5].error,/Unknown action parameter/)
  assert.match(output[7].error,/automatic must be boolean/)
  assert.equal(output[8].ok,true)
})

// This mode uses only synthetic trees and the protocol parser. It never creates
// NSWorkspace/AX observers, reads user apps or asks macOS for permission.
test('history-only pure privacy filters and protocol lifecycle do not observe user applications',()=>{
  const result=spawnSync(binary,['--history-self-test'],{encoding:'utf8',timeout:10000})
  assert.equal(result.status,0,result.stderr)
  assert.match(result.stdout,/history-self-test passed/)
  for(const proof of ['host-before-text','editable-secure','nested-frame','URL-redaction','scope-race','editable-race','canonical-hosts','metadata-budget','history-only','stop'])assert.ok(result.stdout.includes(proof),proof)
})
